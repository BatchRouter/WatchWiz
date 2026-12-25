use std::io::{self, Write};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{CommandFactory, FromArgMatches, Parser};

use crate::events::Kind;
use crate::stream::WatchOptions;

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

pub fn run(primary: bool) -> Result<()> {
    let mut command = Args::command();
    if primary {
        command = command.bin_name("wwz");
        #[cfg(feature = "desktop")]
        {
            command = command.after_help("Launch the desktop app with `wwz desktop`. To watch a path named desktop, use `wwz -- desktop`.");
        }
    }
    let args = Args::from_arg_matches(&command.get_matches()).unwrap_or_else(|error| error.exit());
    let options = WatchOptions {
        paths: args.paths,
        recursive: !args.no_recursive,
        poll: args.poll,
        interval: Duration::from_millis(args.poll_interval_ms),
        kinds: args.kind,
        include: args.include,
        exclude: args.exclude,
        debounce: Duration::from_millis(args.debounce_ms),
        timeout: args.timeout_ms.map(Duration::from_millis),
        max_events: args.max_events,
    };
    let mut out = io::stdout().lock();
    options.run(
        None,
        |ready| {
            if let Some(error) = ready.native_error {
                eprintln!(
                    "watchwiz: using polling because native watch is unavailable ({})",
                    diagnostic(error)
                );
            }
            eprintln!(
                "watchwiz: watching {} path(s) ({})",
                ready.paths, ready.backend
            );
        },
        |path| {
            let skipped = anyhow::anyhow!(
                "cannot read {}, so changes there are not reported. Check its permissions.",
                path.display()
            );
            eprintln!("watchwiz: {}", diagnostic(&skipped));
        },
        |record| {
            record
                .write(&mut out, args.json)
                .and_then(|()| out.flush().map_err(Into::into))
                .context("cannot write event to stdout")
        },
    )
}

/// Error messages can name paths found on disk, so escape their control characters.
pub fn diagnostic(error: &anyhow::Error) -> String {
    let mut text = String::new();
    for ch in format!("{error:#}").chars() {
        if ch.is_control() {
            text.extend(ch.escape_default());
        } else {
            text.push(ch);
        }
    }
    text
}
