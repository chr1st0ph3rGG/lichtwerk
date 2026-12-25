use super::paths;
use crate::State;
use anyhow::{Context, Result, ensure};
use rustix::fd::OwnedFd;
use sqlx::types::Json;
use std::{
    collections::{BTreeMap, HashMap},
    ffi::OsStr,
    fs::File,
    path::{Component, Path},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};
use tokio::{fs, time::timeout};

const MOUNT_CACHE_TTL: Duration = Duration::from_secs(5);

pub(super) type Mounts = BTreeMap<String, String>;

struct Slot<V> {
    value: Mutex<Option<(Instant, V)>>,
    flight: tokio::sync::Mutex<()>,
}

impl<V> Default for Slot<V> {
    fn default() -> Self {
        Self {
            value: Mutex::new(None),
            flight: tokio::sync::Mutex::new(()),
        }
    }
}

impl<V: Clone> Slot<V> {
    fn fresh(&self) -> Option<V> {
        let value = self.value.lock().unwrap_or_else(PoisonError::into_inner);
        value
            .as_ref()
            .filter(|(at, _)| at.elapsed() < MOUNT_CACHE_TTL)
            .map(|(_, value)| value.clone())
    }

    fn store(&self, value: V) {
        *self.value.lock().unwrap_or_else(PoisonError::into_inner) = Some((Instant::now(), value));
    }

    fn clear(&self) {
        *self.value.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

type Probe = Result<(), String>;
type MediaProbes = Mutex<HashMap<String, Arc<Slot<Probe>>>>;

/// Short-lived cache for filesystem probes on request paths. Successful scans
/// and setup checks observe the live filesystem and invalidate it.
#[derive(Clone, Default)]
pub(crate) struct MountCache {
    source: Arc<Slot<Probe>>,
    mounts: Arc<Slot<Result<Mounts, String>>>,
    media: Arc<MediaProbes>,
}

impl MountCache {
    pub(crate) fn invalidate(&self) {
        self.source.clear();
        self.mounts.clear();
        self.media
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

async fn probe_source(state: &State) -> Result<()> {
    let _ = timeout(Duration::from_secs(5), fs::read_dir(&state.settings.source))
        .await
        .context("Opening the media directory timed out")?
        .context("Media directory is unavailable")?;
    Ok(())
}

pub async fn check_source(state: &State) -> Result<()> {
    if let Some(result) = state.mounts.source.fresh() {
        return result.map_err(anyhow::Error::msg);
    }
    let _flight = state.mounts.source.flight.lock().await;
    if let Some(result) = state.mounts.source.fresh() {
        return result.map_err(anyhow::Error::msg);
    }
    let result = probe_source(state).await;
    state.mounts.source.store(
        result
            .as_ref()
            .map(|_| ())
            .map_err(|error| format!("{error:#}")),
    );
    result
}

fn mount_names(mountinfo: &[u8], root: &Path) -> Vec<String> {
    let mut names = Vec::new();
    for line in mountinfo.split(|byte| *byte == b'\n') {
        let Some(target) = line.split(|byte| *byte == b' ').nth(4) else {
            continue;
        };
        let Ok(target) = std::str::from_utf8(target) else {
            continue;
        };
        // mountinfo escapes whitespace and backslashes in path fields.
        let target = target
            .replace(r"\040", " ")
            .replace(r"\011", "\t")
            .replace(r"\012", "\n")
            .replace(r"\134", "\\");
        let target = Path::new(&target);
        if target.parent() == Some(root)
            && let Some(name) = target.file_name().and_then(|name| name.to_str())
        {
            names.push(name.to_owned());
        }
    }
    names.sort_unstable();
    names.dedup();
    names
}

pub(super) async fn directory_identity(state: &State, name: &str) -> Result<String> {
    let directory = open_directory(state, name).await?;
    tokio::task::spawn_blocking(move || {
        let metadata = rustix::fs::fstat(&directory)?;
        let filesystem = rustix::fs::fstatvfs(&directory)?;
        Ok(format!("{:x}:{:x}", filesystem.f_fsid, metadata.st_ino))
    })
    .await?
}

pub(super) async fn discover_mounts(state: &State) -> Result<Mounts> {
    timeout(Duration::from_secs(5), async {
        let root = fs::canonicalize(&state.settings.source)
            .await
            .context("Media directory is unavailable")?;
        #[cfg(target_os = "linux")]
        let mountinfo = fs::read("/proc/self/mountinfo").await?;
        #[cfg(not(target_os = "linux"))]
        let mountinfo = Vec::new();
        #[cfg(test)]
        let mountinfo = if let Some(path) = &state.settings.mountinfo {
            fs::read(path).await?
        } else {
            mountinfo
        };
        let mut names = mount_names(&mountinfo, &root);
        if names.is_empty() {
            names.push(String::new());
        }
        let mut mounts = Mounts::new();
        for name in names {
            let identity = directory_identity(state, &name)
                .await
                .with_context(|| format!("Media mount is unavailable: {}", mount_label(&name)))?;
            mounts.insert(name, identity);
        }
        Ok(mounts)
    })
    .await
    .context("Checking media mounts timed out")?
}

pub(super) fn mount_label(name: &str) -> &str {
    if name.is_empty() {
        "/media/originals"
    } else {
        name
    }
}

fn verify_mounts(expected: &Mounts, mounts: &Mounts) -> Result<()> {
    for (name, identity) in expected {
        let actual = mounts
            .get(name)
            .with_context(|| format!("Media mount is unavailable: {}", mount_label(name)))?;
        ensure!(
            actual == identity,
            "Media mount has changed: {}",
            mount_label(name)
        );
    }
    Ok(())
}

pub(super) async fn check_mounts(state: &State, expected: &Mounts) -> Result<Mounts> {
    let mounts = discover_mounts(state).await?;
    verify_mounts(expected, &mounts)?;
    Ok(mounts)
}

async fn cached_discover_mounts(state: &State) -> Result<Mounts> {
    if let Some(result) = state.mounts.mounts.fresh() {
        return result.map_err(anyhow::Error::msg);
    }
    let _flight = state.mounts.mounts.flight.lock().await;
    if let Some(result) = state.mounts.mounts.fresh() {
        return result.map_err(anyhow::Error::msg);
    }
    let result = discover_mounts(state).await;
    state.mounts.mounts.store(
        result
            .as_ref()
            .map(Clone::clone)
            .map_err(|error| format!("{error:#}")),
    );
    result
}

pub(super) async fn cached_check_mounts(state: &State, expected: &Mounts) -> Result<Mounts> {
    let mounts = cached_discover_mounts(state).await?;
    verify_mounts(expected, &mounts)?;
    Ok(mounts)
}

pub(super) async fn configured_mounts<'e>(
    db: impl sqlx::PgExecutor<'e>,
) -> sqlx::Result<Option<Json<Mounts>>> {
    sqlx::query_scalar!("SELECT mounts AS \"mounts: Json<Mounts>\" FROM gallery_setup",)
        .fetch_optional(db)
        .await
}

pub async fn check_media_source(state: &State, path: &str) -> Result<()> {
    let name = path.split('/').next().unwrap_or_default().to_owned();
    let slot = {
        let mut media = state
            .mounts
            .media
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        media.entry(name).or_default().clone()
    };
    if let Some(result) = slot.fresh() {
        return result.map_err(anyhow::Error::msg);
    }
    let _flight = slot.flight.lock().await;
    if let Some(result) = slot.fresh() {
        return result.map_err(anyhow::Error::msg);
    }
    let result = check_media_source_live(state, path).await;
    slot.store(
        result
            .as_ref()
            .map(|_| ())
            .map_err(|error| format!("{error:#}")),
    );
    result
}

pub async fn check_media_source_live(state: &State, path: &str) -> Result<()> {
    let first = path.split('/').next().unwrap_or_default();
    // The mount keys are verified by the WHERE clauses, so the identities
    // are never NULL and the COALESCE only satisfies compile-time checks.
    let mount = sqlx::query!(
        "SELECT '' AS \"name!\", COALESCE(mounts->>'' ,'') AS \"identity!\" FROM gallery_setup WHERE mounts ? ''
         UNION ALL SELECT $1, COALESCE(mounts->>$1,'') FROM gallery_setup WHERE mounts ? $1",
        first
    )
    .fetch_optional(&state.db)
    .await?;
    let mount = mount.context("Media mount has not been verified by a scan")?;
    let (name, expected) = (mount.name, mount.identity);
    let actual = timeout(Duration::from_secs(5), directory_identity(state, &name))
        .await
        .context("Checking the media mount timed out")??;
    ensure!(
        actual == expected,
        "Media mount has changed: {}",
        mount_label(&name)
    );
    Ok(())
}

pub async fn setup_mounts(state: &State) -> Result<Mounts> {
    let expected = configured_mounts(&state.db)
        .await?
        .map(|mounts| mounts.0)
        .unwrap_or_default();
    let result = check_mounts(state, &expected).await;
    state.mounts.invalidate();
    result
}

fn relative_parts(relative: &str) -> Result<Vec<&OsStr>> {
    Path::new(relative)
        .components()
        .map(|component| match component {
            Component::Normal(name) => Ok(name),
            _ => anyhow::bail!("Invalid relative media path"),
        })
        .collect()
}

pub(super) async fn open_directory(state: &State, relative: &str) -> Result<OwnedFd> {
    let root = state.settings.source.clone();
    let relative = relative.to_owned();
    tokio::task::spawn_blocking(move || {
        let parts = relative_parts(&relative)?;
        Ok(paths::directory(&paths::open_root(&root)?, parts)?)
    })
    .await?
}

pub async fn open_original(state: &State, relative: &str) -> Result<File> {
    let root = state.settings.source.clone();
    let relative = relative.to_owned();
    tokio::task::spawn_blocking(move || {
        let parts = relative_parts(&relative)?;
        let (name, parents) = parts
            .split_last()
            .context("Expected a relative media file path")?;
        let parent = paths::directory(&paths::open_root(&root)?, parents.iter().copied())?;
        Ok(paths::file(&parent, name)?)
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::{Mounts, cached_discover_mounts, check_media_source, mount_names};
    use crate::{Settings, State};
    use std::{
        path::{Path, PathBuf},
        sync::Arc,
        time::Duration,
    };

    fn test_state() -> State {
        let db = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://gallery@127.0.0.1/gallery")
            .expect("database URL");
        State {
            db,
            settings: Arc::new(Settings {
                source: PathBuf::from("/tmp/source"),
                mountinfo: None,
                cache: PathBuf::from("/tmp/cache"),
                cache_bytes: 0,
                web: PathBuf::from("/tmp/web"),
                password: None,
                secure_cookie: false,
                scan_interval: Duration::ZERO,
                tag_script: None,
                scan_plugins_config: None,
                scan_plugins_only: false,
                scan_excludes: Vec::new(),
                trusted_proxies: Vec::new(),
                preview_overrides: Default::default(),
                workers: 1,
            }),
            mounts: Default::default(),
            login: Default::default(),
        }
    }

    #[test]
    fn finds_only_direct_mounts_and_decodes_mountinfo_paths() {
        let mut mounts = br"10 1 0:1 / /media/originals ro - ext4 /dev/one ro
11 10 0:2 / /media/originals/m1 ro - ext4 /dev/one ro
12 10 0:3 / /media/originals/with\040space\011tab\012line\134slash ro - ext4 /dev/two ro
13 11 0:4 / /media/originals/m1/nested ro - ext4 /dev/three ro
14 1 0:2 / /media/originals-other/m2 ro - ext4 /dev/one ro
15 10 0:5 / /media/originals/m1 ro - ext4 /dev/four ro"
            .to_vec();
        mounts.extend_from_slice(b"\n16 10 0:6 / /media/originals/\xffbad ro - ext4 /dev/five ro");
        assert_eq!(
            mount_names(&mounts, Path::new("/media/originals")),
            ["m1", "with space\ttab\nline\\slash"]
        );
    }

    #[tokio::test]
    async fn cached_mount_discovery_reuses_a_value_stored_by_another_flight() -> anyhow::Result<()>
    {
        let state = test_state();
        let flight = state.mounts.mounts.flight.lock().await;
        let expected = Mounts::from([(String::new(), "identity".to_owned())]);
        let stored = expected.clone();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let task = tokio::spawn({
            let state = state.clone();
            async move {
                let _ = started_tx.send(());
                cached_discover_mounts(&state).await
            }
        });
        // On the current-thread test runtime the child runs past its first
        // cache check and waits on the flight lock before this task resumes.
        started_rx.await.expect("child started");
        state.mounts.mounts.store(Ok(stored));
        drop(flight);
        assert_eq!(task.await??, expected);
        Ok(())
    }

    #[tokio::test]
    async fn cached_media_probe_reuses_a_result_stored_by_another_flight() -> anyhow::Result<()> {
        let state = test_state();
        let slot = state
            .mounts
            .media
            .lock()
            .expect("media probes")
            .entry("file.jpg".to_owned())
            .or_default()
            .clone();
        let flight = slot.flight.lock().await;
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let task = tokio::spawn({
            let state = state.clone();
            async move {
                let _ = started_tx.send(());
                check_media_source(&state, "file.jpg").await
            }
        });
        started_rx.await.expect("child started");
        slot.store(Err("cached media outage".into()));
        drop(flight);
        let error = task
            .await?
            .expect_err("stored probe failure must be reused");
        assert_eq!(error.to_string(), "cached media outage");
        Ok(())
    }
}
