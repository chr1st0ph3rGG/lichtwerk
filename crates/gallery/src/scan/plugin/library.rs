use mlua::{Lua, Table};
use rustix::{
    fd::OwnedFd,
    fs::{self, AtFlags, Dir, FileType, Mode, OFlags, Stat},
};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

const READ_LIMIT: u64 = 1024 * 1024;
const LIST_LIMIT: usize = 1024;
const IO_LIMIT: usize = 32;
const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

#[derive(Clone)]
pub(super) struct Library {
    root: Arc<OwnedFd>,
    calls: Arc<AtomicUsize>,
}

impl Library {
    pub(super) async fn open(path: &Path) -> anyhow::Result<Self> {
        let path = path.to_owned();
        let root = tokio::task::spawn_blocking(move || {
            fs::open(path, DIR_FLAGS - OFlags::NOFOLLOW, Mode::empty())
        })
        .await??;
        Ok(Self {
            root: Arc::new(root),
            calls: Arc::new(AtomicUsize::new(0)),
        })
    }

    pub(super) async fn cover_bytes(&self, path: String) -> anyhow::Result<Vec<u8>> {
        let root = Arc::clone(&self.root);
        Ok(tokio::task::spawn_blocking(move || {
            read(
                &root,
                &path,
                crate::tag_media::COVER_MAX_BYTES as u64 + 1,
                0,
            )
        })
        .await??)
    }

    pub(super) fn reset_budget(&self) {
        self.calls.store(0, Ordering::Relaxed);
    }

    pub(super) fn register(&self, lua: &Lua) -> mlua::Result<()> {
        let api = lua.create_table()?;
        let library = self.clone();
        api.set(
            "read",
            lua.create_async_function(
                move |lua, (path, limit, offset): (String, Option<u64>, Option<u64>)| {
                    let library = library.clone();
                    async move {
                        let limit = limit.unwrap_or(READ_LIMIT);
                        if limit > READ_LIMIT {
                            return Err(mlua::Error::RuntimeError(
                                "gallery.fs.read accepts at most 1 MiB per call".into(),
                            ));
                        }
                        let (bytes, missing) = library
                            .run(move |root| read(root, &path, limit, offset.unwrap_or(0)))
                            .await?;
                        Ok((
                            bytes.map(|bytes| lua.create_string(bytes)).transpose()?,
                            missing,
                        ))
                    }
                },
            )?,
        )?;

        let library = self.clone();
        api.set(
            "stat",
            lua.create_async_function(move |lua, path: String| {
                let library = library.clone();
                async move {
                    let (metadata, missing) = library.run(move |root| stat(root, &path)).await?;
                    let info = metadata
                        .map(|metadata| file_info(&lua, metadata))
                        .transpose()?;
                    Ok((info, missing))
                }
            })?,
        )?;

        let library = self.clone();
        api.set(
            "list",
            lua.create_async_function(move |lua, path: String| {
                let library = library.clone();
                async move {
                    let (names, missing) = library.run(move |root| list(root, &path)).await?;
                    Ok((
                        names
                            .map(|names| lua.create_sequence_from(names))
                            .transpose()?,
                        missing,
                    ))
                }
            })?,
        )?;
        let gallery = lua.create_table()?;
        gallery.set("fs", api)?;
        lua.globals().set("gallery", gallery)
    }

    async fn run<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&OwnedFd) -> io::Result<T> + Send + 'static,
    ) -> mlua::Result<(Option<T>, Option<&'static str>)> {
        if self.calls.fetch_add(1, Ordering::Relaxed) >= IO_LIMIT {
            return Err(mlua::Error::RuntimeError(
                "Lua tag script exceeded its filesystem call limit".into(),
            ));
        }
        let root = Arc::clone(&self.root);
        match tokio::task::spawn_blocking(move || operation(&root))
            .await
            .map_err(mlua::Error::external)?
        {
            Ok(value) => Ok((Some(value), None)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok((None, Some("not_found"))),
            Err(error) => Err(mlua::Error::external(error)),
        }
    }
}

fn components(path: &str) -> io::Result<Vec<&str>> {
    if path == "." || path.is_empty() {
        return Ok(Vec::new());
    }
    let parts: Vec<_> = path.split('/').collect();
    if parts.iter().any(|part| matches!(*part, "" | "." | "..")) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected a path relative to the media library",
        ));
    }
    Ok(parts)
}

pub(super) fn validate_file_path(path: &str) -> io::Result<()> {
    if components(path)?.is_empty() || path.contains('\0') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected a relative image path",
        ));
    }
    Ok(())
}

fn directory(root: &OwnedFd, parts: &[&str]) -> io::Result<OwnedFd> {
    let mut current = fs::openat(root, ".", DIR_FLAGS, Mode::empty())?;
    for part in parts {
        // Each opened directory stays pinned by its descriptor during the next lookup.
        current = fs::openat(&current, *part, DIR_FLAGS, Mode::empty())?;
    }
    Ok(current)
}

fn stat(root: &OwnedFd, path: &str) -> io::Result<Stat> {
    let parts = components(path)?;
    let Some((name, parents)) = parts.split_last() else {
        return Ok(fs::fstat(root)?);
    };
    let parent = directory(root, parents)?;
    let metadata = fs::statat(parent, *name, AtFlags::SYMLINK_NOFOLLOW)?;
    match FileType::from_raw_mode(metadata.st_mode) {
        FileType::RegularFile | FileType::Directory => Ok(metadata),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected a regular file or directory",
        )),
    }
}

fn file_info(lua: &Lua, metadata: Stat) -> mlua::Result<Table> {
    let info = lua.create_table()?;
    if FileType::from_raw_mode(metadata.st_mode) == FileType::Directory {
        info.set("kind", "directory")?;
    } else {
        info.set("kind", "file")?;
        info.set("size", metadata.st_size)?;
    }
    Ok(info)
}

fn read(root: &OwnedFd, path: &str, limit: u64, offset: u64) -> io::Result<Vec<u8>> {
    let parts = components(path)?;
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "Expected a regular file");
    let (name, parents) = parts.split_last().ok_or_else(invalid)?;
    let parent = directory(root, parents)?;
    let metadata = fs::statat(&parent, *name, AtFlags::SYMLINK_NOFOLLOW)?;
    if FileType::from_raw_mode(metadata.st_mode) != FileType::RegularFile {
        return Err(invalid());
    }
    let fd = fs::openat(
        parent,
        *name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    if FileType::from_raw_mode(fs::fstat(&fd)?.st_mode) != FileType::RegularFile {
        return Err(invalid());
    }
    let mut file = File::from(fd);
    if offset != 0 {
        file.seek(SeekFrom::Start(offset))?;
    }
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn list(root: &OwnedFd, path: &str) -> io::Result<Vec<String>> {
    let dir = directory(root, &components(path)?)?;
    let mut names = Vec::new();
    for entry in Dir::read_from(dir)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        if matches!(name, "." | "..") {
            continue;
        }
        if names.len() == LIST_LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Directory exceeds the listing limit of 1024 entries",
            ));
        }
        names.push(name.into());
    }
    names.sort_unstable();
    Ok(names)
}
