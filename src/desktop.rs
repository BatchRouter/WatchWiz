mod monitor;
#[cfg(test)]
mod tests;
mod view;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use anyhow::Result;
use eframe::egui::{self, Context, Ui};
use wiz_ui::{Button, Header, Icon, Product};

use crate::events::Kind;
use crate::stream::WatchOptions;
use monitor::{Entry, HISTORY_LIMIT, History, Monitor, Phase, write_log};

const PRODUCT: Product = Product::WatchWiz;
const MAX_ROOTS: usize = 64;
const KINDS: [Kind; 5] = [
    Kind::Create,
    Kind::Modify,
    Kind::Remove,
    Kind::Rename,
    Kind::Other,
];
const FILTER_ID: &str = "watchwiz-event-filter";
const PATH_ID: &str = "watchwiz-root-text";

pub fn run() -> Result<(), String> {
    let pixels: &[u8; 64 * 64 * 4] = include_bytes!("../assets/watchwiz.rgba");
    wiz_ui::start::run(
        PRODUCT.name(),
        eframe::NativeOptions {
            viewport: wiz_ui::frameless(egui::ViewportBuilder::default())
                .with_icon(egui::IconData {
                    rgba: pixels.to_vec(),
                    width: 64,
                    height: 64,
                })
                .with_app_id("com.batchrouter.WatchWiz")
                .with_title(PRODUCT.name())
                .with_inner_size([1130.0, 740.0])
                .with_min_inner_size([760.0, 500.0]),
            ..Default::default()
        },
        Box::new(|creation| {
            wiz_ui::configure_product(&creation.egui_ctx, PRODUCT);
            Ok(Box::<Desktop>::default())
        }),
    )
}

struct WatchSetup {
    roots: Vec<PathBuf>,
    path_input: String,
    recursive: bool,
    poll: bool,
    interval_ms: u64,
    debounce_ms: u64,
    include: String,
    exclude: String,
}

impl Default for WatchSetup {
    fn default() -> Self {
        Self {
            roots: Vec::new(),
            path_input: String::new(),
            recursive: true,
            poll: false,
            interval_ms: 250,
            debounce_ms: 100,
            include: String::new(),
            exclude: String::new(),
        }
    }
}

impl WatchSetup {
    fn options(&self) -> WatchOptions {
        let globs = |text: &str| {
            text.lines()
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect()
        };
        WatchOptions {
            paths: self.roots.clone(),
            recursive: self.recursive,
            poll: self.poll,
            interval: Duration::from_millis(self.interval_ms),
            kinds: Vec::new(),
            include: globs(&self.include),
            exclude: globs(&self.exclude),
            debounce: Duration::from_millis(self.debounce_ms),
            timeout: None,
            max_events: None,
        }
    }
}

#[derive(Default)]
struct Desktop {
    monitor: Monitor,
    setup: WatchSetup,
    frozen: Option<VecDeque<Arc<Entry>>>,
    kind: Option<Kind>,
    query: String,
    selected: Option<Arc<Entry>>,
    export_job: Option<Receiver<Result<PathBuf>>>,
    notice: Option<(String, bool)>,
    settings: Option<wiz_ui::settings::SettingsState>,
    theme_error: Option<String>,
}

impl Desktop {
    fn toggle_watch(&mut self, ctx: &Context, phase: &Phase) {
        if phase.active() {
            self.monitor.stop();
        } else {
            if self.setup.roots.is_empty() {
                self.notice = Some(("Add a file or folder to start watching.".into(), true));
                ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(PATH_ID)));
                return;
            }
            self.notice = None;
            if let Err(error) = self.monitor.start(ctx, self.setup.options()) {
                self.notice = Some((format!("{error:#}"), true));
            }
        }
    }

    fn add_path(&mut self, path: PathBuf) {
        if self.setup.roots.contains(&path) {
            self.notice = Some(("This path is already in the watch list.".into(), false));
        } else if self.setup.roots.len() == MAX_ROOTS {
            self.notice = Some((format!("Add up to {MAX_ROOTS} watch paths."), true));
        } else {
            self.setup.roots.push(path);
            self.notice = None;
        }
    }

    fn toggle_pause(&mut self) {
        self.frozen = match self.frozen.take() {
            Some(_) => None,
            None => Some(
                self.monitor
                    .capture
                    .lock()
                    .expect("capture lock")
                    .history
                    .entries
                    .clone(),
            ),
        };
    }

    fn clear(&mut self) {
        self.monitor.capture.lock().expect("capture lock").history = History::default();
        self.frozen = None;
        self.selected = None;
    }

    fn export(&mut self, ctx: &Context, entries: Vec<Arc<Entry>>) {
        if entries.is_empty() || self.export_job.is_some() {
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export visible WatchWiz events")
            .add_filter("JSON Lines", &["jsonl"])
            .set_file_name("watchwiz-events.jsonl")
            .save_file()
        else {
            return;
        };
        let (send, receive) = mpsc::channel();
        let ctx = ctx.clone();
        match std::thread::Builder::new()
            .name("watchwiz-export".into())
            .spawn(move || {
                let _ = send.send(write_log(path, &entries));
                ctx.request_repaint();
            }) {
            Ok(_) => self.export_job = Some(receive),
            Err(error) => self.notice = Some((format!("Cannot start export: {error}"), true)),
        }
    }

    fn poll_export(&mut self) {
        let Some(job) = &self.export_job else { return };
        self.notice = match job.try_recv() {
            Ok(Ok(path)) => Some((format!("Exported events to {}", path.display()), false)),
            Ok(Err(error)) => Some((format!("Export failed: {error:#}"), true)),
            Err(TryRecvError::Disconnected) => {
                Some(("The export worker stopped unexpectedly.".into(), true))
            }
            Err(TryRecvError::Empty) => return,
        };
        self.export_job = None;
    }

    fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.poll_export();
        if self.export_job.is_some() && ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let phase = self
            .monitor
            .capture
            .lock()
            .expect("capture lock")
            .phase
            .clone();
        let active = phase.active();
        let stopping = active && self.monitor.stopping();
        if self.settings.is_none() {
            let command = egui::Modifiers::COMMAND;
            let pressed = |key| ctx.input_mut(|input| input.consume_key(command, key));
            if pressed(egui::Key::Comma) {
                self.settings = Some(Default::default());
            } else if pressed(egui::Key::Enter) && !stopping {
                self.toggle_watch(&ctx, &phase);
            } else if pressed(egui::Key::F) {
                ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(FILTER_ID)));
            } else if pressed(egui::Key::P) {
                self.toggle_pause();
            }
        }
        Header::new(PRODUCT).window().show_inside(ui, |bar| {
            bar.leading(|ui| {
                let button = if active {
                    Button::primary(
                        Icon::Stop,
                        if stopping {
                            "Stopping…"
                        } else {
                            "Stop watch"
                        },
                    )
                } else {
                    Button::primary(Icon::Play, "Start watch")
                };
                if ui
                    .add_enabled(!stopping, button)
                    .on_hover_text("Ctrl/⌘+Enter")
                    .clicked()
                {
                    self.toggle_watch(&ctx, &phase);
                }
            });
            bar.trailing(|ui| {
                if ui
                    .add(Button::quiet(Icon::Settings, "Settings"))
                    .on_hover_text("Ctrl/⌘+,")
                    .clicked()
                {
                    self.settings = Some(Default::default());
                }
            });
        });
        self.draw(ui, &phase, stopping);
        self.settings_dialog(&ctx);
    }
}

impl eframe::App for Desktop {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}
