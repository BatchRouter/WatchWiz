use std::borrow::Cow;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::events::{Change, Debounce, Filter, Kind, RenameBuffer, RenameSide};
use crate::watch::{Root, Watch};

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
            writeln!(out, "{}", serde_json::to_string(&line)?)?;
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
        let watch = Watch::start(&roots, self.recursive, self.poll, self.interval)?;
        let start = Instant::now();
        ready(Ready {
            paths: roots.len(),
            backend: watch.backend,
            native_error: watch.native_error.as_ref(),
        });
        let mut rename = RenameBuffer::default();
        let mut debounce = Debounce::default();
        let mut emitted = 0;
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

            let wait = time_left
                .into_iter()
                .chain(rename_wait)
                .chain(cancelled.map(|_| Duration::from_millis(50)))
                .min();
            let event = match wait {
                Some(wait) => match watch.events.recv_timeout(wait) {
                    Ok(event) => event,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => bail!("watcher stopped unexpectedly"),
                },
                None => watch
                    .events
                    .recv()
                    .context("watcher stopped unexpectedly")?,
            }
            .context("watcher reported an error and may have missed changes")?;
            if event.event.need_rescan() {
                bail!("watcher reported lost events. Restart the watch or use polling (--poll).");
            }
            rename.push(event);
        }
    }
}
