use std::fs;
use std::time::Instant;

use super::*;

fn wait_for(mut condition: impl FnMut() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "desktop watch deadline"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn desktop_keeps_capturing_while_paused_and_exports_cli_records() {
    let fixture = tempfile::tempdir().unwrap();
    let watched = fixture.path().join("watch");
    fs::create_dir(&watched).unwrap();
    let mut app = Desktop::default();
    app.add_path(watched.clone());
    app.setup.poll = true;
    app.setup.interval_ms = 25;
    app.setup.include = "*.txt".into();
    app.setup.exclude = "secret*.txt".into();
    let ctx = Context::default();
    app.toggle_watch(&ctx, &Phase::Idle);
    let capture = app.monitor.capture.clone();
    wait_for(|| matches!(capture.lock().unwrap().phase, Phase::Watching { .. }));
    app.toggle_pause();
    fs::write(watched.join("secret.txt"), b"ignored").unwrap();
    fs::write(watched.join("created.txt"), b"observed").unwrap();
    wait_for(|| {
        capture.lock().unwrap().history.entries.iter().any(|entry| {
            entry.record.change.kind == Kind::Create && entry.matches_path("created.txt")
        })
    });
    assert!(app.frozen.as_ref().unwrap().is_empty());
    app.toggle_pause();
    assert!(app.frozen.is_none());
    app.monitor.stop();
    wait_for(|| matches!(capture.lock().unwrap().phase, Phase::Stopped));

    let entries: Vec<_> = capture
        .lock()
        .unwrap()
        .history
        .entries
        .iter()
        .cloned()
        .collect();
    let output = fixture.path().join("events.jsonl");
    write_log(output.clone(), &entries).unwrap();
    let records = fs::read_to_string(output).unwrap();
    assert!(!records.contains("secret.txt"));
    assert!(records.lines().any(|line| {
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        value["kind"] == "create" && value["paths"][0].as_str().unwrap().ends_with("created.txt")
    }));
}

#[test]
fn primary_desktop_controls_fit_the_minimum_window() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    wiz_ui::configure_product_local(&ctx, PRODUCT);
    let mut app = Desktop::default();
    let mut frame = || {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(760.0, 500.0),
                )),
                ..Default::default()
            },
            |ui| app.show(ui),
        )
    };
    frame();
    let tree = frame()
        .platform_output
        .accesskit_update
        .expect("accessibility tree");
    for label in [
        "Start watch",
        "Settings",
        "Add file",
        "Add folder",
        "Pause view",
        "Export view",
    ] {
        let bounds = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label))
            .and_then(|(_, node)| node.bounds())
            .unwrap_or_else(|| panic!("missing widget {label}"));
        assert!(
            bounds.x0 >= 0.0 && bounds.x1 <= 760.0 && bounds.y0 >= 0.0 && bounds.y1 <= 500.0,
            "{label} outside minimum window: {bounds:?}"
        );
    }
}
