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
        let mut child = Command::new(env!("CARGO_BIN_EXE_watchwiz"))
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
    assert!(watch.lines.try_recv().is_err());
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

#[test]
fn idle_timeout_exits_successfully_without_json() {
    let root = tempdir().unwrap();
    let mut watch =
        WatchProcess::start(root.path(), &["--json", "--timeout-ms", "100"], "(native)");
    assert!(watch.exit(Duration::from_secs(2)).success());
    assert!(watch.lines.try_recv().is_err());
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
