use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use tempfile::tempdir;

const EVENT_WAIT: Duration = Duration::from_secs(8);

struct WatchProcess {
    child: Child,
    lines: Receiver<String>,
}

impl WatchProcess {
    fn start(root: &Path, args: &[&str], backend: &str) -> Self {
        Self::start_binary(env!("CARGO_BIN_EXE_watchwiz"), root, args, backend)
    }

    fn start_binary(binary: &str, root: &Path, args: &[&str], backend: &str) -> Self {
        let mut child = Command::new(binary)
            .args(args)
            .arg("--")
            .arg(root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start WatchWiz");
        let (send, lines) = mpsc::channel();
        let stdout = child.stdout.take().unwrap();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if send.send(line.expect("read child stdout")).is_err() {
                    break;
                }
            }
        });
        let stderr = child.stderr.take().unwrap();
        let (send, ready) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let _ = send.send(line);
            for line in reader.lines().map_while(Result::ok) {
                eprintln!("{line}");
            }
        });
        let process = Self { child, lines };
        let line = ready.recv_timeout(EVENT_WAIT).expect("watcher readiness");
        assert!(
            line.starts_with("watchwiz: watching ") && line.trim_end().ends_with(backend),
            "expected {backend} watcher: {line}"
        );
        process
    }

    fn event(&self, kind: &str, path: &str) -> Value {
        let start = Instant::now();
        let mut seen = Vec::new();
        while let Ok(line) = self
            .lines
            .recv_timeout(EVENT_WAIT.saturating_sub(start.elapsed()))
        {
            let event: Value = serde_json::from_str(&line).expect("one JSON object per line");
            let paths = event["paths"].as_array().expect("event paths");
            assert!(event["observed_at_ms"].as_u64().unwrap() > 0);
            assert!(
                paths
                    .iter()
                    .all(|path| Path::new(path.as_str().unwrap()).is_absolute())
            );
            if event["kind"] == kind
                && paths
                    .iter()
                    .any(|value| Path::new(value.as_str().unwrap()).ends_with(path))
            {
                return event;
            }
            seen.push(line);
        }
        panic!("missing {kind} for {path}; observed {seen:?}");
    }

    fn exit(&mut self, limit: Duration) -> ExitStatus {
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(start.elapsed() < limit, "watcher exceeded exit deadline");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn assert_no_remaining_output(&self) {
        match self.lines.recv_timeout(EVENT_WAIT) {
            Err(mpsc::RecvTimeoutError::Disconnected) => {}
            Ok(line) => panic!("unexpected watcher output: {line}"),
            Err(mpsc::RecvTimeoutError::Timeout) => panic!("watcher stdout remained open"),
        }
    }
}

#[test]
fn wwz_remains_a_cli_when_piped() {
    let binary = env!("CARGO_BIN_EXE_wwz");
    let no_args = Command::new(binary).output().unwrap();
    assert!(!no_args.status.success());
    assert!(no_args.stdout.is_empty());
    assert!(String::from_utf8_lossy(&no_args.stderr).contains("<PATH>"));

    let root = tempdir().unwrap();
    let mut watch = WatchProcess::start_binary(
        binary,
        root.path(),
        &[
            "--json",
            "--kind",
            "create",
            "--include",
            "wwz-event.txt",
            "--max-events",
            "1",
            "--timeout-ms",
            "8000",
        ],
        "(native)",
    );
    fs::write(root.path().join("wwz-event.txt"), "from the primary CLI").unwrap();
    watch.event("create", "wwz-event.txt");
    assert!(watch.exit(Duration::from_secs(2)).success());
    watch.assert_no_remaining_output();
}

impl Drop for WatchProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn native_watcher_observes_create_modify_rename_remove() {
    let root = tempdir().unwrap();
    let initial = root.path().join("initial.txt");
    let renamed = root.path().join("renamed.txt");
    let edited = root.path().join("edited.txt");
    fs::write(&edited, "initial").unwrap();
    let watch = WatchProcess::start(
        root.path(),
        &["--json", "--timeout-ms", "12000", "--debounce-ms", "0"],
        "(native)",
    );
    fs::write(&initial, "initial").unwrap();
    watch.event("create", "initial.txt");
    fs::write(&edited, "edited and enlarged").unwrap();
    watch.event("modify", "edited.txt");
    fs::rename(&initial, &renamed).unwrap();
    let rename = watch.event("rename", "initial.txt");
    if cfg!(target_os = "linux") {
        assert_eq!(rename["paths"].as_array().unwrap().len(), 2);
    }
    fs::remove_file(&renamed).unwrap();
    watch.event("remove", "renamed.txt");
}

#[test]
fn polling_observes_create_modify_rename_and_remove() {
    let root = tempdir().unwrap();
    let initial = root.path().join("initial.txt");
    let renamed = root.path().join("renamed.txt");
    let mut watch = WatchProcess::start(
        root.path(),
        &[
            "--json",
            "--poll",
            "--poll-interval-ms",
            "30",
            "--kind",
            "create",
            "--kind",
            "modify",
            "--kind",
            "remove",
            "--include",
            "*.txt",
            "--max-events",
            "5",
            "--timeout-ms",
            "10000",
        ],
        "(polling)",
    );
    fs::write(&initial, "initial").unwrap();
    watch.event("create", "initial.txt");
    fs::write(&initial, "edited and enlarged").unwrap();
    watch.event("modify", "initial.txt");
    fs::rename(&initial, &renamed).unwrap();
    watch.event("create", "renamed.txt");
    watch.event("remove", "initial.txt");
    fs::remove_file(&renamed).unwrap();
    watch.event("remove", "renamed.txt");
    assert!(watch.exit(Duration::from_secs(2)).success());
}

#[test]
fn filters_non_recursive_watch_and_exits_on_event_limit() {
    let root = tempdir().unwrap();
    let nested = root.path().join("nested");
    fs::create_dir(&nested).unwrap();
    let mut watch = WatchProcess::start(
        root.path(),
        &[
            "--json",
            "--no-recursive",
            "--kind",
            "create",
            "--include",
            "**/*.txt",
            "--exclude",
            "ignore*.txt",
            "--max-events",
            "1",
            "--timeout-ms",
            "10000",
        ],
        "(native)",
    );
    fs::write(root.path().join("ignore-it.txt"), "excluded").unwrap();
    fs::write(nested.join("child.txt"), "too deep").unwrap();
    fs::write(root.path().join("a.rs"), "unmatched").unwrap();
    fs::write(root.path().join("keep.txt"), "included").unwrap();
    watch.event("create", "keep.txt");
    assert!(watch.exit(Duration::from_secs(2)).success());
    watch.assert_no_remaining_output();
}

#[test]
fn monitors_file_recreation_and_filters_siblings() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("track.txt");
    fs::write(&file, "initial").unwrap();
    let watch = WatchProcess::start(
        &file,
        &[
            "--json",
            "--kind",
            "create",
            "--kind",
            "remove",
            "--include",
            "track.txt",
            "--timeout-ms",
            "12000",
        ],
        "(native)",
    );
    fs::write(dir.path().join("sibling.txt"), "excluded").unwrap();
    fs::remove_file(&file).unwrap();
    watch.event("remove", "track.txt");
    fs::write(&file, "recreated").unwrap();
    watch.event("create", "track.txt");
}

#[cfg(unix)]
#[test]
fn unreadable_subfolder_does_not_stop_the_watch() {
    use std::os::unix::fs::PermissionsExt;

    for (mode, backend) in [(None, "(native)"), (Some("--poll"), "(polling)")] {
        let root = tempdir().unwrap();
        let private = root.path().join("private");
        fs::create_dir(&private).unwrap();
        fs::set_permissions(&private, fs::Permissions::from_mode(0o000)).unwrap();
        let mut args = vec![
            "--json",
            "--poll-interval-ms",
            "30",
            "--timeout-ms",
            "12000",
        ];
        args.extend(mode);
        let watch = WatchProcess::start(root.path(), &args, backend);
        // Long enough for several scans to meet the folder again.
        thread::sleep(Duration::from_millis(200));
        fs::write(root.path().join("beside.txt"), "seen").unwrap();
        watch.event("create", "beside.txt");
        fs::set_permissions(&private, fs::Permissions::from_mode(0o700)).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn removed_or_renamed_root_ends_the_watch_with_an_error() {
    for recreate in [true, false] {
        let dir = tempdir().unwrap();
        let root = dir.path().join("build");
        fs::create_dir(&root).unwrap();
        let mut watch = WatchProcess::start(&root, &["--json"], "(native)");
        if recreate {
            fs::remove_dir(&root).unwrap();
            fs::create_dir(&root).unwrap();
        } else {
            fs::rename(&root, dir.path().join("build.old")).unwrap();
        }
        assert!(!watch.exit(Duration::from_secs(3)).success());
    }
}

#[test]
fn files_made_right_after_a_new_folder_are_reported() {
    let root = tempdir().unwrap();
    let watch = WatchProcess::start(
        root.path(),
        &["--json", "--kind", "create", "--timeout-ms", "12000"],
        "(native)",
    );
    for index in 0..30 {
        let folder = root.path().join(format!("new-{index}/a/b"));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(format!("file-{index}")), "early").unwrap();
    }
    let mut missing: std::collections::HashSet<String> =
        (0..30).map(|index| format!("file-{index}")).collect();
    while !missing.is_empty() {
        let line = watch
            .lines
            .recv_timeout(EVENT_WAIT)
            .unwrap_or_else(|_| panic!("no create event for {missing:?}"));
        let event: Value = serde_json::from_str(&line).unwrap();
        let path = Path::new(event["paths"][0].as_str().unwrap());
        missing.remove(path.file_name().unwrap().to_str().unwrap());
    }
}

#[test]
fn idle_timeout_exits_successfully_without_json() {
    // Use an existing directory so the native backend cannot see creation of
    // the watch root itself around the time the test starts its short watch.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("bench");
    let mut watch = WatchProcess::start(&root, &["--json", "--timeout-ms", "100"], "(native)");
    assert!(watch.exit(Duration::from_secs(2)).success());
    watch.assert_no_remaining_output();
}

#[test]
fn invalid_root_and_glob_fail_without_emitting_json() {
    let root = tempdir().unwrap();
    let bad_root = Command::new(env!("CARGO_BIN_EXE_watchwiz"))
        .arg("--json")
        .arg(root.path().join("absent"))
        .output()
        .unwrap();
    assert!(!bad_root.status.success());
    assert!(bad_root.stdout.is_empty());
    assert!(String::from_utf8_lossy(&bad_root.stderr).contains("cannot resolve watch path"));

    let bad_glob = Command::new(env!("CARGO_BIN_EXE_watchwiz"))
        .args(["--json", "--exclude", "["])
        .arg(root.path())
        .output()
        .unwrap();
    assert!(!bad_glob.status.success());
    assert!(bad_glob.stdout.is_empty());
    assert!(String::from_utf8_lossy(&bad_glob.stderr).contains("invalid --exclude glob"));
}

#[test]
fn diagnostics_escape_control_characters_in_paths() {
    let output = Command::new(env!("CARGO_BIN_EXE_wwz"))
        .args(["--timeout-ms", "100", "missing\u{1b}[2J\nname"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let message = String::from_utf8(output.stderr).unwrap();
    assert!(
        !message.trim_end().contains(char::is_control),
        "{message:?}"
    );
    assert!(message.contains(r"missing\u{1b}[2J\nname"), "{message:?}");
}
