use super::*;
use eframe::egui::{Align, Color32, Frame, Layout, Margin, RichText, ScrollArea, Stroke, vec2};
use wiz_ui::settings::{SettingsPage, SettingsWindow, palette_card, settings_view};
use wiz_ui::{Dropdown, Empty, Notice, NoticeAnswer, SearchField};

const APPEARANCE: [SettingsPage<'static>; 1] = [SettingsPage {
    id: "appearance",
    title: "Appearance",
    keywords: &["theme", "palette", "colors", "colours"],
}];
const LOG_ROW_HEIGHT: f32 = wiz_ui::CONTROL_HEIGHT;

impl Desktop {
    pub(super) fn draw(&mut self, root_ui: &mut Ui, phase: &Phase, stopping: bool) {
        let palette = wiz_ui::palette(root_ui.ctx());
        let footer_frame = Frame::new()
            .fill(palette.panel)
            .inner_margin(Margin::symmetric(16, 8));
        egui::Panel::bottom("watchwiz_status")
            .frame(footer_frame)
            .show_inside(root_ui, |ui| self.status(ui, phase, stopping));
        let sidebar = Frame::new()
            .fill(palette.panel)
            .inner_margin(Margin::same(16));
        egui::Panel::left("watchwiz_workspace")
            .exact_size(288.0)
            .frame(sidebar)
            .show_inside(root_ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("watchwiz-watch-settings")
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add_enabled_ui(!phase.active(), |ui| self.watch_setup(ui));
                    });
            });
        egui::CentralPanel::default()
            .frame(Frame::new().inner_margin(Margin::same(16)))
            .show_inside(root_ui, |ui| self.log(ui, phase));
    }

    fn status(&mut self, ui: &mut Ui, phase: &Phase, stopping: bool) {
        let palette = wiz_ui::palette(ui.ctx());
        let (status, color) = match phase {
            _ if stopping => ("Stopping watch…", palette.muted),
            Phase::Idle => ("Idle", palette.muted),
            Phase::Starting => ("Starting watch…", palette.accent),
            Phase::Watching {
                backend: "native", ..
            } => ("Watching · Native", palette.accent),
            Phase::Watching { .. } => ("Watching · Polling", palette.accent),
            Phase::Stopped => ("Watch stopped", palette.muted),
            Phase::Failed(_) => ("Watch stopped with an error", ui.visuals().error_fg_color),
        };
        ui.horizontal(|ui| {
            ui.label(wiz_ui::fonts::weight(ui.ctx(), status, wiz_ui::fonts::LABEL).color(color));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.export_job.is_some() {
                    ui.label("Exporting events…");
                    ui.spinner();
                } else {
                    ui.label(
                        RichText::new(format!("History limit · {HISTORY_LIMIT} events"))
                            .small()
                            .color(palette.muted),
                    );
                }
            });
        });
        if matches!(phase, Phase::Starting) || stopping {
            wiz_ui::activity_bar(ui);
        }
        // A low window keeps its log: the messages scroll in a third of it.
        let room = ui.ctx().content_rect().height() * 0.3;
        ScrollArea::vertical()
            .id_salt("watchwiz-messages")
            .max_height(room)
            .auto_shrink([false, true])
            .show(ui, |ui| self.messages(ui, phase));
    }

    fn messages(&mut self, ui: &mut Ui, phase: &Phase) {
        if let Phase::Failed(error) = phase {
            let _ = Notice::error(error).show(ui);
        } else if let Phase::Watching {
            fallback: Some(error),
            ..
        } = phase
        {
            let text = format!("Native watch unavailable. Using polling. {error}");
            let _ = Notice::warning(&text).show(ui);
        }
        if let Phase::Watching {
            unreadable: Some(path),
            ..
        } = phase
        {
            let text = format!("Cannot read {path}, so changes there are not reported.");
            let _ = Notice::error(&text).show(ui);
        }
        if let Some((message, error)) = &self.notice {
            let notice = if *error {
                Notice::error(message)
            } else {
                Notice::info(message)
            };
            if matches!(notice.dismissible().show(ui), Some(NoticeAnswer::Dismiss)) {
                self.notice = None;
            }
        }
    }

    fn watch_setup(&mut self, ui: &mut Ui) {
        ui.heading(wiz_ui::fonts::heading(ui.ctx(), "Watch paths"));
        ui.horizontal(|ui| {
            if ui.add(Button::secondary(Icon::File, "Add file")).clicked()
                && let Some(paths) = rfd::FileDialog::new()
                    .set_title("Choose files to watch")
                    .pick_files()
            {
                for path in paths {
                    self.add_path(path);
                }
            }
            if ui
                .add(Button::secondary(Icon::Folder, "Add folder"))
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_title("Choose a folder to watch")
                    .pick_folder()
            {
                self.add_path(path);
            }
        });
        let path_label = ui.label("Path to a file or folder");
        let mut add = false;
        ui.horizontal(|ui| {
            let response = ui
                .add(
                    wiz_ui::text_edit(ui, &mut self.setup.path_input)
                        .id(egui::Id::new(PATH_ID))
                        .desired_width((ui.available_width() - 42.0).max(0.0))
                        .hint_text("Paste a path"),
                )
                .labelled_by(path_label.id);
            let submitted =
                response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            let clicked = ui
                .add(Button::quiet(Icon::Add, "Add path").icon_only())
                .clicked();
            add = (clicked || submitted) && !self.setup.path_input.is_empty();
            if add {
                response.request_focus();
            }
        });
        if add {
            let path = PathBuf::from(std::mem::take(&mut self.setup.path_input));
            self.add_path(path);
        }
        let palette = wiz_ui::palette(ui.ctx());
        if self.setup.roots.is_empty() {
            ui.label(
                RichText::new("No paths selected")
                    .small()
                    .color(palette.muted),
            );
        }
        let mut remove = None;
        for (index, path) in self.setup.roots.iter().enumerate() {
            ui.push_id(index, |ui| {
                ui.horizontal(|ui| {
                    let label = path.to_string_lossy();
                    let width = (ui.available_width() - 40.0).max(0.0);
                    ui.allocate_ui_with_layout(
                        vec2(width, wiz_ui::CONTROL_HEIGHT),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_width(width);
                            ui.add(egui::Label::new(label.as_ref()).truncate())
                                .on_hover_text(label.as_ref());
                        },
                    );
                    if ui
                        .add(
                            Button::quiet(Icon::Close, &format!("Remove {}", path.display()))
                                .icon_only(),
                        )
                        .clicked()
                    {
                        remove = Some(index);
                    }
                });
            });
        }
        if let Some(index) = remove {
            self.setup.roots.remove(index);
        }

        ui.add_space(12.0);
        ui.separator();
        ui.heading(wiz_ui::fonts::heading(ui.ctx(), "Capture options"));
        wiz_ui::checkbox(ui, &mut self.setup.recursive, "Include subfolders");
        wiz_ui::checkbox(ui, &mut self.setup.poll, "Use polling");
        ui.collapsing("Path globs and timing", |ui| {
            ui.label(
                RichText::new("Enter one root-relative glob per line. Use / between folders.")
                    .small()
                    .color(palette.muted),
            );
            glob_field(ui, "Include globs", &mut self.setup.include, "**/*.txt");
            glob_field(ui, "Exclude globs", &mut self.setup.exclude, "generated/**");
            ui.horizontal(|ui| {
                let label = ui.label("Debounce");
                ui.add(
                    egui::DragValue::new(&mut self.setup.debounce_ms)
                        .range(0..=60_000)
                        .suffix(" ms"),
                )
                .labelled_by(label.id);
            });
            ui.add_enabled_ui(self.setup.poll, |ui| {
                ui.horizontal(|ui| {
                    let label = ui.label("Poll interval");
                    ui.add(
                        egui::DragValue::new(&mut self.setup.interval_ms)
                            .range(1..=60_000)
                            .suffix(" ms"),
                    )
                    .labelled_by(label.id);
                });
            });
        });
    }

    fn log(&mut self, ui: &mut Ui, phase: &Phase) {
        let ctx = ui.ctx().clone();
        let palette = wiz_ui::palette(&ctx);
        let (mut live, mut evicted) = {
            let capture = self.monitor.capture.lock().expect("capture lock");
            (capture.history.entries.clone(), capture.history.evicted)
        };
        let snapshot = self.frozen.as_ref().unwrap_or(&live);
        let mut retained = snapshot.len();
        ui.horizontal_wrapped(|ui| {
            ui.label(wiz_ui::fonts::heading(ui.ctx(), "Event log").size(23.0));
            ui.label(
                RichText::new(format!("{retained} retained"))
                    .small()
                    .color(palette.muted),
            );
        });
        ui.horizontal_wrapped(|ui| {
            let button = if self.frozen.is_some() {
                Button::secondary(Icon::Refresh, "Resume view")
            } else {
                Button::secondary(Icon::View, "Pause view")
            };
            if ui
                .add(button)
                .on_hover_text("Ctrl/⌘+P · Capture continues while paused")
                .clicked()
            {
                self.toggle_pause();
            }
            if ui
                .add_enabled(retained > 0, Button::quiet(Icon::Trash, "Clear log"))
                .clicked()
            {
                self.clear();
                live.clear();
                evicted = 0;
                retained = 0;
                ctx.request_repaint();
            }
        });
        ui.horizontal(|ui| {
            let mut kinds = vec![(None, "All events")];
            kinds.extend(KINDS.map(|kind| (Some(kind), kind.label())));
            ui.add(Dropdown::new("Event type", &mut self.kind, &kinds));
            ui.add(
                SearchField::new(&mut self.query, "Filter by path")
                    .id(egui::Id::new(FILTER_ID))
                    .shortcut(),
            )
            .on_hover_text("Ctrl/⌘+F");
        });
        let query = self.query.to_lowercase();
        let entries = self.frozen.as_ref().unwrap_or(&live);
        let visible: Vec<_> = entries
            .iter()
            .filter(|entry| {
                self.kind
                    .is_none_or(|kind| entry.record.change.kind == kind)
                    && entry.matches_path(&query)
            })
            .cloned()
            .collect();
        if self
            .selected
            .as_ref()
            .is_some_and(|selected| !visible.iter().any(|entry| Arc::ptr_eq(entry, selected)))
        {
            self.selected = None;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!("{} shown", visible.len()))
                    .small()
                    .color(palette.muted),
            );
            if self.frozen.is_some() {
                ui.label(RichText::new("View paused").small().color(palette.accent));
            }
            if evicted > 0 {
                ui.label(
                    RichText::new(format!("{evicted} older events rolled out"))
                        .small()
                        .color(palette.muted),
                );
            }
            if ui
                .add_enabled(
                    self.export_job.is_none() && !visible.is_empty(),
                    Button::quiet(Icon::Document, "Export view"),
                )
                .on_hover_text("Save the visible events as JSON Lines")
                .clicked()
            {
                self.export(&ctx, visible.clone());
            }
        });
        if let Some(selected) = &self.selected {
            ui.horizontal(|ui| {
                if ui.add(Button::quiet(Icon::Copy, "Copy path")).clicked() {
                    ctx.copy_text(
                        selected
                            .record
                            .change
                            .paths
                            .iter()
                            .map(|path| path.to_string_lossy())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                }
                ui.add(egui::Label::new(&selected.path).truncate())
                    .on_hover_text(&selected.path);
            });
        }
        let log_fill = Frame::new()
            .fill(palette.panel)
            .stroke(Stroke::new(1.0_f32, palette.line))
            .corner_radius(8.0)
            .inner_margin(Margin::same(10));
        log_fill.show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ui.horizontal(|ui| {
                log_cell(ui, "Time (UTC)", 112.0, palette.muted);
                log_cell(ui, "Event", 105.0, palette.muted);
                ui.label(RichText::new("Path").small().color(palette.muted));
            });
            ui.separator();
            if visible.is_empty() {
                let (title, sentence) = if retained != 0 {
                    ("No events match the current filters.", "")
                } else if phase.active() {
                    ("Waiting for filesystem changes…", "")
                } else {
                    ("No events yet", "Add a file or folder, then start a watch.")
                };
                // A low window has no room for the empty page, only for one line.
                if ui.available_height() < 110.0 {
                    let line = if sentence.is_empty() { title } else { sentence };
                    ui.label(RichText::new(line).color(palette.muted));
                } else {
                    let _ = Empty::new(Icon::List, title, sentence).show(ui);
                }
            } else {
                ScrollArea::vertical()
                    .id_salt("watchwiz-log")
                    .auto_shrink([false, false])
                    .stick_to_bottom(self.frozen.is_none())
                    .show_rows(ui, LOG_ROW_HEIGHT, visible.len(), |ui, range| {
                        for index in range {
                            self.log_row(ui, &visible[index]);
                        }
                    });
            }
        });
    }

    fn log_row(&mut self, ui: &mut Ui, entry: &Arc<Entry>) {
        let palette = wiz_ui::palette(ui.ctx());
        let record = &entry.record;
        let mut kind = record.change.kind.label().to_owned();
        if let Some(side) = record.change.rename_side {
            kind.push_str(" · ");
            kind.push_str(side.label());
        }
        ui.push_id(Arc::as_ptr(entry), |ui| {
            ui.horizontal(|ui| {
                log_cell(ui, clock(record.observed_at_ms), 112.0, palette.muted);
                log_cell(ui, kind, 105.0, palette.accent);
                let selected = self
                    .selected
                    .as_ref()
                    .is_some_and(|row| Arc::ptr_eq(row, entry));
                if ui
                    .add_sized(
                        [ui.available_width(), LOG_ROW_HEIGHT],
                        egui::Button::selectable(selected, &entry.path)
                            .right_text("")
                            .truncate()
                            .frame_when_inactive(selected),
                    )
                    .on_hover_text(&entry.path)
                    .clicked()
                {
                    self.selected = Some(entry.clone());
                }
            });
        });
    }

    pub(super) fn settings_dialog(&mut self, ctx: &Context) {
        let Some(mut navigation) = self.settings.take() else {
            return;
        };
        let close = SettingsWindow::new().show(ctx, |ui| {
            settings_view(ui, &mut navigation, &APPEARANCE, |ui, _| {
                palette_card(ui, PRODUCT);
            });
        });
        if !close {
            self.settings = Some(navigation);
        }
    }
}

fn log_cell(ui: &mut Ui, text: impl Into<String>, width: f32, color: Color32) {
    ui.allocate_ui_with_layout(
        vec2(width, LOG_ROW_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add(
                egui::Label::new(RichText::new(text).color(color).monospace().small()).truncate(),
            );
        },
    );
}

fn clock(ms: u128) -> String {
    let seconds = ms / 1_000;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        seconds / 3_600 % 24,
        seconds / 60 % 60,
        seconds % 60,
        ms % 1_000
    )
}

fn glob_field(ui: &mut Ui, name: &str, value: &mut String, hint: &str) {
    let label = ui.label(name);
    ui.add(
        egui::TextEdit::multiline(value)
            .desired_rows(2)
            .desired_width(f32::INFINITY)
            .hint_text(hint),
    )
    .labelled_by(label.id);
}
