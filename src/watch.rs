use std::collections::BTreeMap;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TrySendError};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, ensure};
use notify::event::{CreateKind, EventKindMask, ModifyKind};
use notify::{
    Config, ErrorKind, Event, EventKind, PollWatcher, RecommendedWatcher, RecursiveMode, Watcher,
};

pub struct Root {
    path: PathBuf,
    directory: bool,
}

impl Root {
    pub fn resolve(path: &Path) -> Result<Self> {
        let absolute = path
            .canonicalize()
            .with_context(|| format!("cannot resolve watch path {}", path.display()))?;
        let metadata = absolute
            .metadata()
            .with_context(|| format!("cannot inspect watch path {}", path.display()))?;
        ensure!(
            metadata.is_dir() || metadata.is_file(),
            "watch path {} must be a regular file or directory",
            path.display()
        );
        Ok(Self {
            path: absolute,
            directory: metadata.is_dir(),
        })
    }

    pub fn relative<'a>(&'a self, path: &'a Path, recursive: bool) -> Option<&'a Path> {
        if !self.directory {
            return (self.path == path)
                .then(|| self.path.file_name().map(Path::new))
                .flatten();
        }

        let relative = path.strip_prefix(&self.path).ok()?;
        if relative.as_os_str().is_empty() {
            return Some(Path::new("."));
        }
        (recursive || relative.components().count() == 1).then_some(relative)
    }
}

fn watch_paths(roots: &[Root], recursive: bool) -> BTreeMap<&Path, RecursiveMode> {
    let mut paths = BTreeMap::new();
    for root in roots {
        let (path, mode) = if root.directory {
            let mode = if recursive {
                RecursiveMode::Recursive
            } else {
                RecursiveMode::NonRecursive
            };
            (root.path.as_path(), mode)
        } else {
            // Watch the containing directory so atomic replacement and recreation of a
            // watched file keep generating events. The output filter selects the file.
            (
                root.path.parent().expect("a regular file has a parent"),
                RecursiveMode::NonRecursive,
            )
        };
        let covered = path.ancestors().skip(1).any(|ancestor| {
            roots
                .iter()
                .any(|root| recursive && root.directory && root.path == ancestor)
        });
        if !covered {
            paths
                .entry(path)
                .and_modify(|previous| {
                    if mode == RecursiveMode::Recursive {
                        *previous = mode;
                    }
                })
                .or_insert(mode);
        }
    }
    paths
}

const QUEUE_SIZE: usize = 8_192;

pub struct Observation {
    pub event: Event,
    pub instant: Instant,
    pub time: SystemTime,
}

/// Tells a directory apart from a new one under the same name. `None` once there is none.
fn identity(path: &Path) -> Option<(u64, u64)> {
    let metadata = path.metadata().ok().filter(Metadata::is_dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some((metadata.dev(), metadata.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        Some((0, 0))
    }
}

struct Directory {
    path: PathBuf,
    mode: RecursiveMode,
    identity: Option<(u64, u64)>,
}

pub struct Watch {
    // Also keeps the backend alive until the stream ends.
    watcher: Box<dyn Watcher>,
    directories: Vec<Directory>,
    pub events: mpsc::Receiver<notify::Result<Observation>>,
    overflow: Arc<AtomicBool>,
    pub backend: &'static str,
    pub native_error: Option<anyhow::Error>,
}

impl Watch {
    pub fn start(roots: &[Root], recursive: bool, poll: bool, interval: Duration) -> Result<Self> {
        let paths = watch_paths(roots, recursive);
        let config = Config::default()
            .with_follow_symlinks(false)
            .with_event_kinds(EventKindMask::ALL & !EventKindMask::ALL_ACCESS)
            .with_poll_interval(interval);
        if poll {
            return Self::install::<PollWatcher>(&paths, config, "polling");
        }
        match Self::install::<RecommendedWatcher>(&paths, config.clone(), "native") {
            Ok(watch) => Ok(watch),
            Err(error) => {
                let mut watch = Self::install::<PollWatcher>(&paths, config, "polling")
                    .with_context(|| format!("native watch is unavailable ({error:#})"))?;
                watch.native_error = Some(error);
                Ok(watch)
            }
        }
    }

    fn install<W: Watcher + 'static>(
        paths: &BTreeMap<&Path, RecursiveMode>,
        config: Config,
        backend: &'static str,
    ) -> Result<Self> {
        let (send, events) = mpsc::sync_channel(QUEUE_SIZE);
        let overflow = Arc::new(AtomicBool::new(false));
        let producer_overflow = overflow.clone();
        let mut watcher = W::new(
            move |event: notify::Result<Event>| {
                let message = event.map(|event| Observation {
                    event,
                    instant: Instant::now(),
                    time: SystemTime::now(),
                });
                if matches!(send.try_send(message), Err(TrySendError::Full(_))) {
                    producer_overflow.store(true, Ordering::Relaxed);
                }
            },
            config,
        )
        .with_context(|| format!("cannot start {backend} watcher"))?;

        let mut directories = Vec::new();
        for (&path, &mode) in paths {
            directories.push(Directory {
                path: path.to_owned(),
                mode,
                identity: identity(path),
            });
            watcher
                .watch(path, mode)
                .with_context(|| format!("cannot use {backend} watch on {}", path.display()))?;
        }
        Ok(Self {
            watcher: Box::new(watcher),
            directories,
            events,
            overflow,
            backend,
            native_error: None,
        })
    }

    /// Whether the watch is still complete enough to go on after this error: an entry below
    /// the watched folders vanished or cannot be read.
    pub fn can_skip(&self, error: &notify::Error) -> bool {
        let local = match &error.kind {
            ErrorKind::PathNotFound => true,
            ErrorKind::Io(error) => matches!(
                error.kind(),
                io::ErrorKind::NotFound
                    | io::ErrorKind::NotADirectory
                    | io::ErrorKind::PermissionDenied
            ),
            _ => false,
        };
        local
            && !error.paths.is_empty()
            && !error.paths.iter().any(|path| {
                self.directories
                    .iter()
                    .any(|directory| directory.path.starts_with(path))
            })
    }

    /// A native watch stays with the directory it opened, not with the name. Returns a watched
    /// directory that is gone or has been replaced. Polling follows the name by itself.
    pub fn replaced(&self) -> Option<&Path> {
        self.directories
            .iter()
            .filter(|_| self.backend == "native")
            .find(|directory| identity(&directory.path) != directory.identity)
            .map(|directory| directory.path.as_path())
    }

    /// Like `replaced`, for an event that removes or renames a watched directory. It also sees
    /// a new directory that took over the old inode number.
    pub fn removed_by(&self, event: &Event) -> Option<&Path> {
        if self.backend != "native"
            || !matches!(
                event.kind,
                EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
            )
        {
            return None;
        }
        self.directories
            .iter()
            .filter(|directory| event.paths.contains(&directory.path))
            // FSEvents can repeat old flags, so only trust it when the directory changed.
            .find(|directory| {
                !cfg!(target_os = "macos") || identity(&directory.path) != directory.identity
            })
            .map(|directory| directory.path.as_path())
    }

    /// inotify watches a new folder only after reporting it, so files made in between have no
    /// event. Returns the files already in the folder that `event` created.
    pub fn files_in_new_folder(&mut self, event: &Event) -> Vec<PathBuf> {
        if !cfg!(target_os = "linux")
            || self.backend != "native"
            || event.kind != EventKind::Create(CreateKind::Folder)
        {
            return Vec::new();
        }
        let Some(folder) = event.paths.first().filter(|path| {
            self.directories.iter().any(|directory| {
                directory.mode == RecursiveMode::Recursive && path.starts_with(&directory.path)
            })
        }) else {
            return Vec::new();
        };
        // The backend answers only after it has added the new watches, so nothing made after
        // the listing can be missed.
        let _ = self.watcher.configure(Config::default());
        // A folder that is already gone or unreadable has nothing to list.
        let Ok(entries) = fs::read_dir(folder) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| !kind.is_dir()))
            .map(|entry| entry.path())
            .collect()
    }

    pub fn check_overflow(&self) -> Result<()> {
        ensure!(
            !self.overflow.load(Ordering::Relaxed),
            "event queue overflowed and may have missed changes"
        );
        Ok(())
    }
}
