use rustix::{
    fd::OwnedFd,
    fs::{self, FileType, Mode, OFlags},
};
use std::{
    ffi::OsStr,
    fs::File,
    io,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
};

const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

pub(super) fn open_root(path: &Path) -> io::Result<OwnedFd> {
    Ok(fs::open(path, DIR_FLAGS - OFlags::NOFOLLOW, Mode::empty())?)
}

pub(super) fn directory(
    root: &OwnedFd,
    parts: impl IntoIterator<Item = impl AsRef<OsStr>>,
) -> io::Result<OwnedFd> {
    let mut current = fs::openat(root, ".", DIR_FLAGS, Mode::empty())?;
    for part in parts {
        current = fs::openat(&current, part.as_ref(), DIR_FLAGS, Mode::empty())?;
    }
    Ok(current)
}

pub(super) fn file(parent: &OwnedFd, name: &OsStr) -> io::Result<File> {
    // O_PATH pins the entry without opening it for I/O before the type check.
    let fd = fs::openat(
        parent,
        name,
        OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    if FileType::from_raw_mode(fs::fstat(&fd)?.st_mode) != FileType::RegularFile {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected a regular file",
        ));
    }
    File::open(descriptor_path(&fd))
}

// Keep the descriptor open while a path-based API uses this Linux procfs entry.
pub(crate) fn descriptor_path(file: &impl AsRawFd) -> PathBuf {
    Path::new("/proc/self/fd").join(file.as_raw_fd().to_string())
}
