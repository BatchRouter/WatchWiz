use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use eframe::egui;

use crate::stream::{Record, WatchOptions};

pub(super) const HISTORY_LIMIT: usize = 4_096;

pub(super) struct Entry {
    pub record: Record,
    pub path: String,
    search_path: String,
}

impl Entry {
    fn new(record: Record) -> Self {
        let path = record
            .change
            .paths
            .iter()
            .map(|path| {
                let path = path.to_string_lossy();
                if path.chars().any(char::is_control) {
                    format!("{path:?}")
                } else {
                    path.into_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(" → ");
        let search_path = path.to_lowercase();
        Self {
            record,
            path,
            search_path,
        }
    }

    pub fn matches_path(&self, query: &str) -> bool {
        self.search_path.contains(query)
    }
}

#[derive(Default)]
pub(super) struct History {
    pub entries: VecDeque<Arc<Entry>>,
    pub evicted: u64,
}

impl History {
    fn push(&mut self, entry: Entry) {
        if self.entries.len() == HISTORY_LIMIT {
            self.entries.pop_front();
            self.evicted += 1;
        }
        self.entries.push_back(Arc::new(entry));
    }
}

#[derive(Clone, Default)]
pub(super) enum Phase {
    #[default]
    Idle,
    Starting,
    Watching {
        backend: &'static str,
        fallback: Option<String>,
        /// The latest folder that cannot be read.
        unreadable: Option<String>,
    },
    Stopped,
    Failed(String),
}

impl Phase {
    pub fn active(&self) -> bool {
        matches!(self, Self::Starting | Self::Watching { .. })
    }
}

#[derive(Default)]
pub(super) struct Capture {
    pub history: History,
    pub phase: Phase,
}

#[derive(Default)]
pub(super) struct Monitor {
    pub capture: Arc<Mutex<Capture>>,
    cancel: Arc<AtomicBool>,
}

impl Monitor {
    pub fn start(&mut self, ctx: &egui::Context, options: WatchOptions) -> Result<()> {
        {
            let mut capture = self.capture.lock().expect("capture lock");
            ensure!(!capture.phase.active(), "a watch is already running");
            capture.phase = Phase::Starting;
        }
        self.cancel = Arc::default();
        let capture = self.capture.clone();
        let cancel = self.cancel.clone();
        let ctx = ctx.clone();
        let result = std::thread::Builder::new()
            .name("watchwiz-capture".to_owned())
            .spawn(move || {
                let result = options.run(
                    Some(&cancel),
                    |ready| {
                        capture.lock().expect("capture lock").phase = Phase::Watching {
                            backend: ready.backend,
                            fallback: ready.native_error.map(|error| format!("{error:#}")),
                            unreadable: None,
                        };
                        ctx.request_repaint();
                    },
                    |path| {
                        if let Phase::Watching { unreadable, .. } =
                            &mut capture.lock().expect("capture lock").phase
                        {
                            *unreadable = Some(path.display().to_string());
                        }
                        ctx.request_repaint();
                    },
                    |record| {
                        let entry = Entry::new(record);
                        capture.lock().expect("capture lock").history.push(entry);
                        ctx.request_repaint_after(Duration::from_millis(32));
                        Ok(())
                    },
                );
                capture.lock().expect("capture lock").phase = match result {
                    Ok(()) => Phase::Stopped,
                    Err(error) => Phase::Failed(format!("{error:#}")),
                };
                ctx.request_repaint();
            })
            .context("cannot create the watch worker");
        if result.is_err() {
            self.capture.lock().expect("capture lock").phase = Phase::Idle;
        }
        result.map(|_| ())
    }

    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn stopping(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop();
    }
}

pub(super) fn write_log(path: PathBuf, entries: &[Arc<Entry>]) -> Result<PathBuf> {
    use std::io::{BufWriter, Write};

    // Write through a link, so the file it points to gets the export and the link stays.
    let target = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
    let parent = target
        .parent()
        .context("export needs a containing directory")?;
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = tempfile::Builder::new();
    // A new export gets the usual permissions under the umask, not the private temporary ones.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    let mut temp = builder
        .tempfile_in(parent)
        .with_context(|| format!("cannot prepare export in {}", parent.display()))?;
    {
        let mut writer = BufWriter::new(temp.as_file_mut());
        for entry in entries {
            entry.record.write(&mut writer, true)?;
        }
        writer.flush()?;
    }
    #[cfg(unix)]
    if let Ok(old) = std::fs::metadata(&target) {
        temp.as_file().set_permissions(old.permissions())?;
    }
    temp.persist(&target)
        .with_context(|| format!("cannot save {}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{Change, Kind};

    #[cfg(unix)]
    #[test]
    fn export_keeps_links_and_permissions() {
        use std::fs;
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dir = tempfile::tempdir().unwrap();
        let mode = |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode();
        let plain = dir.path().join("plain");
        fs::write(&plain, "").unwrap();
        let new = dir.path().join("new.jsonl");
        write_log(new.clone(), &[]).unwrap();
        assert_eq!(mode(&new), mode(&plain));

        let shared = dir.path().join("shared.jsonl");
        fs::write(&shared, "old").unwrap();
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o664)).unwrap();
        let link = dir.path().join("link.jsonl");
        symlink(&shared, &link).unwrap();
        write_log(link.clone(), &[]).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(mode(&shared) & 0o777, 0o664);
        assert_eq!(fs::read_to_string(&shared).unwrap(), "");
    }

    #[test]
    fn history_evicts_only_the_oldest_records() {
        let mut history = History::default();
        for index in 0..HISTORY_LIMIT + 2 {
            history.push(Entry::new(Record {
                change: Change {
                    kind: Kind::Modify,
                    paths: vec![PathBuf::from("fixture.txt")],
                    rename_side: None,
                },
                observed_at_ms: index as u128,
            }));
        }
        assert_eq!(history.entries.len(), HISTORY_LIMIT);
        assert_eq!(history.evicted, 2);
        assert_eq!(history.entries.front().unwrap().record.observed_at_ms, 2);
        assert_eq!(
            history.entries.back().unwrap().record.observed_at_ms,
            HISTORY_LIMIT as u128 + 1
        );
    }
}
