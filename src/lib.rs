mod cli;
#[cfg(feature = "desktop")]
mod desktop;
mod events;
mod stream;
mod watch;

use std::ffi::OsStr;
use std::io;
#[cfg(feature = "desktop")]
use std::io::IsTerminal;
use std::path::Path;
use std::process::ExitCode;

/// Dispatch from either the primary launcher or the original streaming binary.
pub fn entry(primary: bool) -> ExitCode {
    let result = if desktop_requested(primary) {
        launch_desktop()
    } else {
        cli::run(primary)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error)
            if error
                .downcast_ref::<io::Error>()
                .is_some_and(|error| error.kind() == io::ErrorKind::BrokenPipe) =>
        {
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("watchwiz: {}", cli::diagnostic(&error));
            ExitCode::FAILURE
        }
    }
}

fn desktop_requested(primary: bool) -> bool {
    let mut args = std::env::args_os();
    let executable = args.next();
    let first = args.next();
    #[cfg(feature = "desktop")]
    let interactive = io::stdin().is_terminal() && io::stdout().is_terminal();
    #[cfg(not(feature = "desktop"))]
    let interactive = false;
    route_desktop(
        primary,
        executable.as_deref(),
        first.as_deref(),
        args.next().is_some(),
        interactive,
    )
}

fn route_desktop(
    primary: bool,
    executable: Option<&OsStr>,
    first: Option<&OsStr>,
    more: bool,
    interactive: bool,
) -> bool {
    match first {
        Some(arg) => primary && arg == "desktop" && !more,
        None => {
            let staged = executable
                .and_then(|path| Path::new(path).file_name())
                .is_some_and(|name| {
                    name.eq_ignore_ascii_case("watchwiz-desktop")
                        || name.eq_ignore_ascii_case("watchwiz-desktop.exe")
                });
            staged || (primary && interactive)
        }
    }
}

fn launch_desktop() -> anyhow::Result<()> {
    #[cfg(feature = "desktop")]
    {
        desktop::run()
            .map_err(|error| anyhow::anyhow!("could not open the desktop window: {error}"))
    }
    #[cfg(not(feature = "desktop"))]
    anyhow::bail!("this build does not include the desktop app")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_routing_preserves_piped_and_explicit_cli_invocations() {
        let route = |primary, name: &str, first: Option<&str>, more, interactive| {
            route_desktop(
                primary,
                Some(OsStr::new(name)),
                first.map(OsStr::new),
                more,
                interactive,
            )
        };
        assert!(route(true, "wwz", None, false, true));
        assert!(route(true, "wwz", Some("desktop"), false, false));
        assert!(route(
            false,
            "staged/WatchWiz-Desktop.Exe",
            None,
            false,
            false
        ));
        assert!(!route(true, "wwz", None, false, false));
        assert!(!route(false, "watchwiz", None, false, true));
        assert!(!route(false, "watchwiz", Some("desktop"), false, true));
        assert!(!route(true, "wwz", Some("desktop"), true, true));
        assert!(!route(
            true,
            "watchwiz-desktop",
            Some("--version"),
            false,
            false
        ));
    }
}
