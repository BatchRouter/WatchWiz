use std::borrow::Cow;
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use notify::event::CreateKind;
use notify::{Event, EventKind};
use serde::Serialize;

use crate::events::{Change, Debounce, Filter, Kind, RenameBuffer, RenameSide};
use crate::watch::{Observation, Root, Watch};

/// How often a native watch checks that its folders are still there.
const FOLDER_CHECK: Duration = Duration::from_millis(500);
/// How long the last events of a lost folder have to arrive.
const LAST_EVENTS: Duration = Duration::from_millis(100);

#[derive(Clone, Debug)]
pub struct Record {
    pub change: Change,
    pub observed_at_ms: u128,
}

#[derive(Serialize)]
struct JsonEvent<'a> {
    kind: Kind,
    paths: Vec<Cow<'a, str>>,
    observed_at_ms: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    rename_side: Option<RenameSide>,
}

/// JSON leaves DEL and the C1 controls as they are, and a terminal can act on them. The escaped
/// form decodes to the same text.
fn json_text(value: &impl Serialize) -> serde_json::Result<String> {
    let text = serde_json::to_string(value)?;
    if !text.contains(char::is_control) {
        return Ok(text);
    }
    let mut escaped = String::with_capacity(text.len() + 16);
    for ch in text.chars() {
        if ch.is_control() {
            escaped.push_str(&format!("\\u{:04x}", ch as u32));
        } else {
            escaped.push(ch);
        }
    }
    Ok(escaped)
}

impl Record {
    pub fn write(&self, out: &mut impl Write, json: bool) -> Result<()> {
        let paths = self
            .change
            .paths
            .iter()
            .map(|path| path.to_string_lossy())
            .collect::<Vec<_>>();
        if json {
            let line = JsonEvent {
                kind: self.change.kind,
                paths,
                observed_at_ms: self.observed_at_ms,
                rename_side: self.change.rename_side,
            };
            writeln!(out, "{}", json_text(&line)?)?;
        } else {
            write!(out, "{}  {}", self.observed_at_ms, self.change.kind.label())?;
            if let Some(side) = self.change.rename_side {
                write!(out, " ({})", side.label())?;
            }
            for (index, path) in paths.iter().enumerate() {
                let separator = if index == 0 { "  " } else { " -> " };
                if path.chars().any(char::is_control) {
                    write!(out, "{separator}{path:?}")?;
                } else {
                    write!(out, "{separator}{path}")?;
                }
            }
            writeln!(out)?;
        }
        Ok(())
    }
}

pub struct WatchOptions {
    pub paths: Vec<PathBuf>,
    pub recursive: bool,
    pub poll: bool,
    pub interval: Duration,
    pub kinds: Vec<Kind>,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub debounce: Duration,
    pub timeout: Option<Duration>,
    pub max_events: Option<u64>,
}

pub struct Ready<'a> {
    pub paths: usize,
    pub backend: &'static str,
    pub native_error: Option<&'a anyhow::Error>,
}

impl WatchOptions {
    pub fn run(
        &self,
        cancelled: Option<&AtomicBool>,
        ready: impl FnOnce(Ready<'_>),
        // Told once about each folder that cannot be read.
        mut skipped: impl FnMut(&Path),
        mut emit: impl FnMut(Record) -> Result<()>,
    ) -> Result<()> {
        let roots = self
            .paths
            .iter()
            .map(|path| Root::resolve(path))
            .collect::<Result<Vec<_>>>()?;
        let filter = Filter::new(
            &roots,
            self.recursive,
            &self.kinds,
            &self.include,
            &self.exclude,
        )?;
        let mut watch = Watch::start(&roots, self.recursive, self.poll, self.interval)?;
        let start = Instant::now();
        ready(Ready {
            paths: roots.len(),
            backend: watch.backend,
            native_error: watch.native_error.as_ref(),
        });
        let mut rename = RenameBuffer::default();
        let mut debounce = Debounce::default();
        let mut emitted = 0;
        let mut unreadable = HashSet::new();
        let mut lost: Option<(PathBuf, Instant)> = None;
        let mut checked = Instant::now();
        loop {
            if cancelled.is_some_and(|cancelled| cancelled.load(Ordering::Relaxed)) {
                return Ok(());
            }
            watch.check_overflow()?;
            let time_left = self
                .timeout
                .map(|time| time.saturating_sub(start.elapsed()));
            if time_left == Some(Duration::ZERO) {
                return Ok(());
            }
            if lost.is_none() && checked.elapsed() >= FOLDER_CHECK {
                checked = Instant::now();
                lost = watch.replaced().map(|path| (path.to_owned(), checked));
            }

            let rename_wait = rename.wait();
            if rename_wait == Some(Duration::ZERO) {
                let observation = rename.pop().expect("ready observation is buffered");
                let received_at = observation.instant;
                let observed_at_ms = observation
                    .time
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis();
                if let Some(change) = filter.apply(observation)
                    && debounce.allows(&change, received_at, self.debounce)
                {
                    emit(Record {
                        change,
                        observed_at_ms,
                    })?;
                    emitted += 1;
                    if self.max_events == Some(emitted) {
                        return Ok(());
                    }
                }
                continue;
            }
            if rename_wait.is_none()
                && let Some((path, since)) = &lost
                && since.elapsed() >= LAST_EVENTS
            {
                bail!(
                    "the watched folder {} was removed or renamed. Start the watch again once it is there.",
                    path.display()
                );
            }

            let wait = time_left
                .into_iter()
                .chain(rename_wait)
                .chain(cancelled.map(|_| Duration::from_millis(50)))
                .chain((watch.backend == "native").then_some(FOLDER_CHECK))
                .chain(lost.as_ref().map(|_| LAST_EVENTS))
                .min();
            let message = match wait {
                Some(wait) => match watch.events.recv_timeout(wait) {
                    Ok(message) => message,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => bail!("watcher stopped unexpectedly"),
                },
                None => watch
                    .events
                    .recv()
                    .context("watcher stopped unexpectedly")?,
            };
            let event = match message {
                Ok(event) => event,
                Err(error) if watch.can_skip(&error) => {
                    // A vanished entry has nothing left to report, so only say what is unreadable.
                    if let notify::ErrorKind::Io(cause) = &error.kind
                        && cause.kind() == std::io::ErrorKind::PermissionDenied
                    {
                        for path in error.paths {
                            if !unreadable.contains(&path) {
                                skipped(&path);
                                unreadable.insert(path);
                            }
                        }
                    }
                    continue;
                }
                Err(error) => {
                    return Err(error)
                        .context("watcher reported an error and may have missed changes");
                }
            };
            if event.event.need_rescan() {
                bail!("watcher reported lost events. Restart the watch or use polling (--poll).");
            }
            if lost.is_none() {
                lost = watch
                    .removed_by(&event.event)
                    .map(|path| (path.to_owned(), Instant::now()));
            }
            let files = watch.files_in_new_folder(&event.event);
            rename.push(event);
            for file in files {
                rename.push(Observation {
                    event: Event::new(EventKind::Create(CreateKind::File)).add_path(file),
                    instant: Instant::now(),
                    time: SystemTime::now(),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::json_text;

    #[test]
    fn json_escapes_the_controls_a_terminal_acts_on() {
        let name = "a\u{9b}31m\u{7f}\u{1b}é";
        let text = json_text(&name).unwrap();
        assert_eq!(text, r#""a\u009b31m\u007f\u001bé""#);
        assert_eq!(serde_json::from_str::<String>(&text).unwrap(), name);
    }
}
