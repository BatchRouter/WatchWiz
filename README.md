<p align="center"><img src=".github/wiz-mark.svg" width="96" height="96" alt=""></p>
<h1 align="center">WatchWiz</h1>
<p align="center">See files change live on your desktop and stream events into your scripts.</p>

## Install

**[Download the universal installer for WatchWiz (.ewz)](https://github.com/BatchRouter/WatchWiz/releases/latest/download/WatchWiz-Setup.ewz)**

Windows, macOS and Linux, on x64 and ARM64.

Open the file with [ExeWiz](https://batchrouter.github.io/ExeWiz/). To install several apps at once, use [StoreWiz](https://batchrouter.github.io/StoreWiz/). Native downloads are also available below. [Installer SHA-256 checksums](https://github.com/BatchRouter/WatchWiz/releases/latest/download/SHA256SUMS)


---

**Windows x64 · PowerShell with [Scoop](https://scoop.sh/)**

```powershell
scoop install https://raw.githubusercontent.com/BatchRouter/StartWiz/main/bucket/watchwiz.json
```

**macOS and Linux · Terminal**

```sh
installer=$(curl -q -fsSL --proto '=https' --proto-redir '=https' https://batchrouter.github.io/WatchWiz/install.sh) && [ -n "$installer" ] && sh -c "$installer" sh v0.3.3
```

<details>
<summary>Portable archives, standalone Windows installer, and PATH</summary>

Download and run the standalone Windows installer from a folder where you can save the script. [Read the installer](https://batchrouter.github.io/WatchWiz/install.ps1).

```powershell
Invoke-WebRequest 'https://batchrouter.github.io/WatchWiz/install.ps1' -UseBasicParsing -OutFile install.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1 v0.3.3
```

The standalone Windows installer creates the WatchWiz Start menu shortcut. Add `%LOCALAPPDATA%\WatchWiz` to `PATH` on Windows or `${XDG_BIN_HOME:-$HOME/.local/bin}` on macOS and Linux to run `wwz` by name. Each archive and installer includes `wwz` and the original `watchwiz` command. Run `wwz --version` to verify the installation. With Rust installed, run `cargo install --locked --path .` from a checkout to install into Cargo's binary directory.

The scripts are also in each release: [install.sh](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/install.sh) and [install.ps1](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/install.ps1).

</details>

### Downloads

| System | Installer | Without installing |
| --- | --- | --- |
| Every system, with [ExeWiz](https://github.com/BatchRouter/ExeWiz) | [WatchWiz-Setup.ewz](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/WatchWiz-Setup.ewz) |  |
| Windows x64 | [Setup](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/watchwiz-windows-x64-setup.exe) | [ZIP](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/watchwiz-0.3.3-x86_64-pc-windows-msvc.zip) |
| Windows ARM64 | [Setup](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/watchwiz-windows-arm64-setup.exe) | [ZIP](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/watchwiz-0.3.3-aarch64-pc-windows-msvc.zip) |
| macOS 11 or later | [Disk image](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/watchwiz-macos-universal.dmg), [Package](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/watchwiz-macos-universal.pkg) | [Apple silicon](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/watchwiz-0.3.3-aarch64-apple-darwin.tar.gz), [Intel](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/watchwiz-0.3.3-x86_64-apple-darwin.tar.gz) |
| Linux x64 | [DEB](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/watchwiz-linux-x64.deb), [RPM](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/watchwiz-linux-x64.rpm) | [AppImage](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/watchwiz-linux-x64.AppImage), [tar.gz](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/watchwiz-0.3.3-x86_64-unknown-linux-gnu.tar.gz) |
| Linux ARM64 | [DEB](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/watchwiz-linux-arm64.deb), [RPM](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/watchwiz-linux-arm64.rpm) | [AppImage](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/watchwiz-linux-arm64.AppImage), [tar.gz](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/watchwiz-0.3.3-aarch64-unknown-linux-gnu.tar.gz) |

The Windows setup, DEB and RPM put WatchWiz in the app menu and `wwz` on your `PATH`. On macOS the disk image and the package have the app. The package also puts the commands on your `PATH`, and the archives have the commands only. [SHA256SUMS](https://github.com/BatchRouter/WatchWiz/releases/download/v0.3.3/SHA256SUMS) lists the checksum of every file. The programs are not signed by Microsoft or Apple, so your system can warn when you open one. On Linux you need glibc 2.35 or later and OpenGL.

[Website](https://batchrouter.github.io/WatchWiz/) · [Downloads](https://github.com/BatchRouter/WatchWiz/releases) · [Docs](https://batchrouter.github.io/DocWiz/watchwiz/) · [Contribute](CONTRIBUTING.md)

## Quick start

Open WatchWiz from the Windows Start menu or run `wwz desktop`. Running `wwz` without arguments from an interactive terminal also opens the desktop. Add a file or folder and choose **Start watch**. Save or rename a file in the watched location to see the event in the log.

Filter the log by event kind or path. **Pause view** freezes the displayed history while the watch continues. **Resume view** brings the display up to date. The live log retains the latest 4,096 events and reports how many older records rolled out. **Export view** saves the events that match the current view filters as JSON Lines. Choose **Stop watch** when finished.

Use Ctrl+Enter to start or stop, Ctrl+F to focus the path filter, Ctrl+P to pause or resume the view, and Ctrl+, for settings. On macOS, use Command for those shortcuts.

To stream changes in a terminal, supply one or more paths. Press Ctrl+C to stop.

```sh
wwz .
```

For automation, collect up to 10 creation or modification events in the next 15 seconds. The command accepts multiple paths, including individual files. It exits successfully when either bound is reached.

```sh
wwz --json --kind create --kind modify --max-events 10 --timeout-ms 15000 .
```

Stream Rust source changes under an existing `src` directory and omit a `generated` subdirectory. Quote globs so WatchWiz can match them against changes after startup.

```sh
wwz --include '**/*.rs' --exclude 'generated/**' ./src
```

## Features

In builds with DesignWiz 0.9 or later, settings groups have borders by default. To hide them in WatchWiz and other compatible Wiz apps, turn off **Show settings borders** in [ShellWiz](https://batchrouter.github.io/ShellWiz/) under **Themes**.

- Use **Capture options** to choose recursive coverage, polling, include and exclude globs, and timing for the next desktop watch. Add one glob per line. The event-kind and path text filters above the desktop log apply to the retained history immediately.
- `wwz --help` lists terminal options. `watchwiz` continues to work for existing scripts. With redirected input or output, `wwz` requires a path unless you explicitly request `wwz desktop`. To monitor a relative path named `desktop`, use `wwz -- desktop`.
- Watch files or directories with the operating system's native backend. Directory watches are recursive by default. Use `--no-recursive` to watch only each directory and its direct entries. An individual file watch survives removal and recreation under the same name while its parent directory stays available.
- Filter by `--kind` (`create`, `modify`, `remove`, `rename`, `other`) and repeatable `--include` and `--exclude` globs. Globs use `/` as the separator and match paths relative to each watched directory. The root directory itself matches `.` and an individual file matches its basename. At least one included path admits an event. Excluded and out-of-scope paths are omitted. On a paired rename an included endpoint can admit the other in-scope, non-excluded endpoint.
- Tune duplicate suppression with `--debounce-ms`. The first matching event is emitted immediately. Repeats with the same kind and paths are suppressed for the next 100 ms by default. A removal resets duplicate suppression for a subsequent creation or modification at the same path, even if `--kind` hides the removal. Set it to `0` to keep duplicate records. Reads and access-only events are ignored.
- Get human-readable lines by default or newline-delimited JSON with `--json`. Use `--max-events` to count emitted lines after filtering and `--timeout-ms` to bound the time after setup. Standard error carries the readiness line and diagnostics. A missing input path, invalid glob, watcher error, or reported lost events exits with an error. So does removing or renaming a watched folder (for a watched file, the folder that holds it) under a native watch. A folder below it that cannot be read is skipped with a warning.
- Use `--poll` on mounts where notifications are unreliable, such as some network filesystems and Windows-hosted mounts inside WSL. WatchWiz also falls back to polling if native startup fails. Adjust the polling interval with `--poll-interval-ms` (250 ms by default). Polling compares snapshots, so it can miss changes that are undone between scans or that preserve the observed metadata. Lower intervals increase filesystem I/O.

Each JSON event has `kind`, an array of absolute `paths`, and `observed_at_ms`, the milliseconds since the Unix epoch when the backend delivered the event. When the backend identifies both rename endpoints, the source comes first. If only one known endpoint is included, the event also has `rename_side` equal to `from` or `to`. Operating systems can deliver one endpoint at a time or omit the direction. Polling generally shows a rename as a create and a remove.

```json
{"kind":"create","paths":["/home/sam/project/src/main.rs"],"observed_at_ms":1797282000123}
```

Paths are shown using the platform's absolute spelling. Windows paths can have a verbatim prefix, and names containing characters outside Unicode use replacement characters in the text output. Editors that replace files on save can generate several events. Live capture begins when a watch starts. The desktop keeps its retained events across watch restarts until you clear the log or close WatchWiz.

## Research and benchmarks

The [latency harness](bench/latency.py) compares the time from the test process initiating a file create to reading its matching JSON line, using a local disposable directory and matching filenames. The measurement includes the write, backend delivery, WatchWiz processing, output flushing, and pipe read.

One Windows 11 run used an AMD Ryzen 5 3600, an NTFS temporary directory containing 200 synthetic files, and the optimized WatchWiz 0.1.0 binary. Each backend saw 30 timed creates and emitted the expected records. The poll interval was 250 ms. These are measurements from this small local workload. [Raw observations](bench/windows-ntfs.json)

| Backend | Median | 95th percentile | Maximum |
| --- | ---: | ---: | ---: |
| Native | 1.52 ms | 53.28 ms | 56.10 ms |
| Polling | 107.67 ms | 262.73 ms | 272.17 ms |

![WatchWiz create-to-JSON latency on a logarithmic millisecond axis. Native median 1.52 ms, p95 53.28 ms. Polling median 107.67 ms, p95 262.73 ms.](bench/windows-ntfs.png)

Reproduce the Windows run with Python 3 and the optimized binary.

```powershell
cargo build --locked --release
python bench/latency.py target/release/watchwiz.exe
```

## Build from source

Use Rust 1.92 or later with the MSVC C++ build tools on Windows or a native linker on Linux and macOS. On Linux, install the OpenGL, X11 and Wayland development libraries that [BuildWiz](https://github.com/BatchRouter/BuildWiz/blob/main/scripts/app.py) lists as `LINUX_BUILD`. The Linux desktop uses a graphical session with a desktop file chooser portal or Zenity.

```sh
cargo build --locked --release
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

The integration tests launch the compiled CLI and observe writes to disposable files and directories. Use `cargo build --locked --release --no-default-features` for a terminal-only build.

To see changes in the window while you write them, use [live mode](https://github.com/BatchRouter/CoreWiz/blob/dev/AI/instructions/live.md) from CoreWiz.

## The Wiz family

Use WatchWiz for live change events and [SearchWiz](https://github.com/BatchRouter/SearchWiz) for indexed file lookup. Explore the suite in [StartWiz](https://batchrouter.github.io/StartWiz/) and its shared workspace in [CoreWiz](https://github.com/BatchRouter/CoreWiz).

## License

WatchWiz is licensed under the [Apache License 2.0](LICENSE).
