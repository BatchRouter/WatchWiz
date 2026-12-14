mod events;
mod watch;

use std::borrow::Cow;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use clap::Parser;
use serde::Serialize;

use events::{Change, Debounce, Filter, Kind, RenameBuffer, RenameSide};
use watch::{Root, Watch};

#[derive(Parser)]
#[command(name = "watchwiz", bin_name = "watchwiz", version, about)]
struct Args {
    /// Existing files and directories to watch
    #[arg(value_name = "PATH", required = true)]
    paths: Vec<PathBuf>,

    /// Emit one JSON object per line
    #[arg(long)]
    json: bool,

    /// Only watch the supplied directories and their immediate entries
    #[arg(long)]
    no_recursive: bool,

    /// Include events matching any of these root-relative globs (repeatable)
    #[arg(long, value_name = "GLOB")]
    include: Vec<String>,

    /// Suppress paths matching any of these root-relative globs (repeatable)
    #[arg(long, value_name = "GLOB")]
    exclude: Vec<String>,

    /// Emit only these kinds of events (repeatable)
    #[arg(long, value_enum)]
    kind: Vec<Kind>,

    /// Suppress repeated identical events for this interval (0 disables)
    #[arg(long, default_value_t = 100, value_name = "MS")]
    debounce_ms: u64,

    /// Exit successfully after emitting this many events
    #[arg(long, value_name = "COUNT", value_parser = clap::value_parser!(u64).range(1..))]
    max_events: Option<u64>,

    /// Exit successfully this long after watch setup, even if no events arrive
    #[arg(long, value_name = "MS", value_parser = clap::value_parser!(u64).range(1..))]
    timeout_ms: Option<u64>,

    /// Use polling even when native notifications are available
    #[arg(long)]
    poll: bool,

    /// Interval between scans when using polling
    #[arg(long, default_value_t = 250, value_name = "MS", value_parser = clap::value_parser!(u64).range(1..))]
    poll_interval_ms: u64,
}

#[derive(Serialize)]
struct JsonEvent<'a> {
    kind: Kind,
    paths: Vec<Cow<'a, str>>,
    observed_at_ms: u128,
    #[serde(skip_serializing_if = "Option::is_none")]
    rename_side: Option<RenameSide>,
}

fn write_event(
    out: &mut impl Write,
    json: bool,
    change: &Change,
    observed_at_ms: u128,
) -> Result<()> {
    let paths = change
        .paths
        .iter()
        .map(|path| path.to_string_lossy())
        .collect::<Vec<_>>();
    if json {
        let line = JsonEvent {
            kind: change.kind,
            paths,
            observed_at_ms,
            rename_side: change.rename_side,
        };
        // Build the complete record before writing so JSON serialization cannot
        // leave a partial line. Treat stdout errors uniformly in main.
        writeln!(out, "{}", serde_json::to_string(&line)?)?;
    } else {
        write!(out, "{observed_at_ms}  {}", change.kind.label())?;
        if let Some(side) = change.rename_side {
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
    out.flush()?;
    Ok(())
}

fn run(args: Args) -> Result<()> {
    let recursive = !args.no_recursive;
    let roots = args
        .paths
        .iter()
        .map(|path| Root::resolve(path))
        .collect::<Result<Vec<_>>>()?;
    let filter = Filter::new(&roots, recursive, &args.kind, &args.include, &args.exclude)?;
    let watch = Watch::start(
        &roots,
        recursive,
        args.poll,
        Duration::from_millis(args.poll_interval_ms),
    )?;
    let start = Instant::now();
    eprintln!(
        "watchwiz: watching {} path(s) ({})",
        roots.len(),
        watch.backend
    );

    let mut out = io::stdout().lock();
    let mut rename = RenameBuffer::default();
    let mut debounce = Debounce::default();
    let mut emitted = 0;
    let window = Duration::from_millis(args.debounce_ms);
    let runtime = args.timeout_ms.map(Duration::from_millis);
    loop {
        watch.check_overflow()?;
        let time_left = runtime.map(|duration| duration.saturating_sub(start.elapsed()));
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
                && debounce.allows(&change, received_at, window)
            {
                write_event(&mut out, args.json, &change, observed_at_ms)
                    .context("cannot write event to stdout")?;
                emitted += 1;
                if args.max_events == Some(emitted) {
                    return Ok(());
                }
            }
            continue;
        }

        let wait = time_left.into_iter().chain(rename_wait).min();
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
            bail!("watcher reported lost events. Restart the watch or use --poll.");
        }
        rename.push(event);
    }
}

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error)
            if error
                .downcast_ref::<io::Error>()
                .is_some_and(|error| error.kind() == io::ErrorKind::BrokenPipe) =>
        {
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("watchwiz: {error:#}");
            ExitCode::FAILURE
        }
    }
}
