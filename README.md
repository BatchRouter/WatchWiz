<p align="center"><img src=".github/wiz-mark.svg" width="96" height="96" alt=""></p>
<h1 align="center">WatchWiz</h1>
<p align="center">See files change as it happens, then stream the events to a script.</p>

## Install

**[Download the universal installer for WatchWiz (.ewz)](https://github.com/BatchRouter/StartWiz/releases/latest/download/WatchWiz-Setup.ewz)**

Windows x64 · macOS Intel and Apple Silicon · Linux x64.

Open the file with [ExeWiz](https://github.com/BatchRouter/ExeWiz). StartWiz opens with WatchWiz selected and downloads it after you confirm. The ExeWiz preview runs on Windows and Linux x64. For macOS or ARM64, use the native downloads below. [Installer SHA-256 checksums](https://github.com/BatchRouter/StartWiz/releases/latest/download/SHA256SUMS)

---

**Windows x64 · PowerShell with [Scoop](https://scoop.sh/)**

```powershell
scoop install https://raw.githubusercontent.com/BatchRouter/StartWiz/main/bucket/watchwiz.json
```

**macOS Intel or Apple Silicon and Linux x64 · Terminal**

```sh
installer=$(curl -q -fsSL --proto '=https' --proto-redir '=https' https://batchrouter.github.io/WatchWiz/install.sh) && [ -n "$installer" ] && sh -c "$installer" sh v0.1.1
```

<details>
<summary>Portable archives, standalone Windows installer, and PATH</summary>

Download and run the standalone Windows installer from a folder where you can save the script. [Read the installer](https://batchrouter.github.io/WatchWiz/install.ps1).

```powershell
Invoke-WebRequest 'https://batchrouter.github.io/WatchWiz/install.ps1' -UseBasicParsing -OutFile install.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1 v0.1.1
```

Add `%LOCALAPPDATA%\WatchWiz` to PATH after using the standalone Windows installer. Add `${XDG_BIN_HOME:-$HOME/.local/bin}` to `PATH` on macOS and Linux to run `watchwiz` by name. With Rust installed, run `cargo install --locked --path .` from a checkout to install into Cargo's binary directory.

**Portable downloads**

[Windows x64 ZIP](https://github.com/BatchRouter/WatchWiz/releases/download/v0.1.1/watchwiz-0.1.1-x86_64-pc-windows-msvc.zip) · [macOS Intel tar.gz](https://github.com/BatchRouter/WatchWiz/releases/download/v0.1.1/watchwiz-0.1.1-x86_64-apple-darwin.tar.gz) · [macOS Apple Silicon tar.gz](https://github.com/BatchRouter/WatchWiz/releases/download/v0.1.1/watchwiz-0.1.1-aarch64-apple-darwin.tar.gz) · [Linux x64 tar.gz](https://github.com/BatchRouter/WatchWiz/releases/download/v0.1.1/watchwiz-0.1.1-x86_64-unknown-linux-gnu.tar.gz) · [SHA256SUMS](https://github.com/BatchRouter/WatchWiz/releases/download/v0.1.1/SHA256SUMS)

</details>

[Website](https://batchrouter.github.io/WatchWiz/) · [Downloads](https://github.com/BatchRouter/WatchWiz/releases) · [Docs](https://batchrouter.github.io/DocWiz/watchwiz/) · [Contribute](CONTRIBUTING.md)

## Quick start

Watch the current directory and save or rename a file in a second terminal or editor. Press Ctrl+C to stop.

```sh
watchwiz .
```

For automation, collect up to 10 creation or modification events in the next 15 seconds. The command accepts multiple paths, including individual files. It exits successfully when either bound is reached.

```sh
watchwiz --json --kind create --kind modify --max-events 10 --timeout-ms 15000 .
```

Stream Rust source changes under an existing `src` directory and omit a `generated` subdirectory. Quote globs so WatchWiz can match them against changes after startup.

```sh
watchwiz --include '**/*.rs' --exclude 'generated/**' ./src
```

## Features

- Watch files or directories with the operating system's native backend. Directory watches are recursive by default. Use `--no-recursive` to watch only each directory and its direct entries. An individual file watch survives removal and recreation under the same name while its parent directory stays available.
- Filter by `--kind` (`create`, `modify`, `remove`, `rename`, `other`) and repeatable `--include` and `--exclude` globs. Globs use `/` as the separator and match paths relative to each watched directory. The root directory itself matches `.` and an individual file matches its basename. At least one included path admits an event. Excluded and out-of-scope paths are omitted. On a paired rename an included endpoint can admit the other in-scope, non-excluded endpoint.
- Tune duplicate suppression with `--debounce-ms`. The first matching event is emitted immediately. Repeats with the same kind and paths are suppressed for the next 100 ms by default. Set it to `0` to keep duplicate records. Reads and access-only events are ignored.
- Get human-readable lines by default or newline-delimited JSON with `--json`. Use `--max-events` to count emitted lines after filtering and `--timeout-ms` to bound the time after setup. Standard error carries the readiness line and diagnostics. A missing input path, invalid glob, watcher error, or reported lost events exits with an error.
- Use `--poll` on mounts where notifications are unreliable, such as some network filesystems and Windows-hosted mounts inside WSL. WatchWiz also falls back to polling if native startup fails. Adjust the polling interval with `--poll-interval-ms` (250 ms by default). Polling compares snapshots, so it can miss changes that are undone between scans or that preserve the observed metadata. Lower intervals increase filesystem I/O.

Each JSON event has `kind`, an array of absolute `paths`, and `observed_at_ms`, the milliseconds since the Unix epoch when the backend delivered the event. When the backend identifies both rename endpoints, the source comes first. If only one known endpoint is included, the event also has `rename_side` equal to `from` or `to`. Operating systems can deliver one endpoint at a time or omit the direction. Polling generally shows a rename as a create and a remove.

```json
{"kind":"create","paths":["/home/sam/project/src/main.rs"],"observed_at_ms":1797282000123}
```

Paths are shown using the platform's absolute spelling. Windows paths can have a verbatim prefix, and names containing characters outside Unicode use replacement characters in the text output. Editors that replace files on save can generate several events. WatchWiz follows events from the current watch and does not provide an inventory or persistent history.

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

Use Rust 1.91 or later with the MSVC C++ build tools on Windows or a native linker on Linux and macOS.

```sh
cargo build --locked --release
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

The integration tests launch the compiled CLI and modify temporary directories and files. See `watchwiz --help` for the full option list.

## The Wiz family

Use WatchWiz for live change events and [SearchWiz](https://github.com/BatchRouter/SearchWiz) for indexed file lookup. Explore the suite in [StartWiz](https://batchrouter.github.io/StartWiz/) and its shared workspace in [CoreWiz](https://github.com/BatchRouter/CoreWiz).

## License

WatchWiz is licensed under the [Apache License 2.0](LICENSE).
