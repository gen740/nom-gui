//! egui front-end: a resizable build tree, a fixed grid of per-job log panes,
//! and a nom-style status line.

use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText};

use crate::model::{fmt_duration, Build, BuildState, Model};

/// Messages flowing from the `nix` reader thread to the UI.
pub enum AppEvent {
    Nix(crate::nix_log::NixEvent),
    /// Process exited; `true` on success.
    Finished(bool),
}

pub struct App {
    model: Model,
    rx: Receiver<AppEvent>,
    /// Title shown in the tree header (the command we ran).
    command: String,
}

impl App {
    pub fn new(slot_count: usize, rx: Receiver<AppEvent>, command: String) -> Self {
        Self { model: Model::new(slot_count), rx, command }
    }

    /// Drain everything the reader thread has queued. Bounded so a flood can't
    /// stall a single frame indefinitely — leftovers wait for the next repaint.
    fn pump(&mut self) {
        let mut budget = 50_000;
        while budget > 0 {
            match self.rx.try_recv() {
                Ok(AppEvent::Nix(ev)) => self.model.apply(ev),
                Ok(AppEvent::Finished(ok)) => self.model.finish(ok),
                Err(_) => break,
            }
            budget -= 1;
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.pump();
        handle_zoom(ctx);

        // Keep the elapsed clock ticking while the build runs.
        if !self.model.finished {
            ctx.request_repaint_after(Duration::from_millis(250));
        }

        egui::TopBottomPanel::bottom("status")
            .frame(egui::Frame::default().inner_margin(6.0).fill(Color32::from_gray(20)))
            .show(ctx, |ui| status_line(ui, &self.model));

        egui::SidePanel::left("tree")
            .resizable(true)
            .default_width(340.0)
            .show(ctx, |ui| tree_view(ui, &self.model, &self.command));

        egui::CentralPanel::default().show(ctx, |ui| pane_grid(ui, &self.model));
    }
}

fn handle_zoom(ctx: &egui::Context) {
    // Ctrl/Cmd + scroll zooms the whole UI (tree + panes). Keyboard +/- is
    // handled natively by egui.
    let scroll = ctx.input(|i| {
        if i.modifiers.command || i.modifiers.ctrl {
            i.raw_scroll_delta.y
        } else {
            0.0
        }
    });
    if scroll != 0.0 {
        let z = (ctx.zoom_factor() * (1.0 + scroll * 0.0015)).clamp(0.4, 4.0);
        ctx.set_zoom_factor(z);
    }
}

fn state_color(state: BuildState) -> Color32 {
    match state {
        BuildState::Running => Color32::from_rgb(240, 200, 80),
        BuildState::Done => Color32::from_rgb(120, 200, 120),
        BuildState::Failed => Color32::from_rgb(230, 100, 100),
    }
}

fn state_icon(state: BuildState) -> &'static str {
    match state {
        BuildState::Running => "⏵",
        BuildState::Done => "✔",
        BuildState::Failed => "✖",
    }
}

fn status_line(ui: &mut egui::Ui, model: &Model) {
    let c = model.counts();
    let elapsed = fmt_duration(model.start.elapsed().as_secs());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let mono = |ui: &mut egui::Ui, s: &str, col: Color32| {
            ui.label(RichText::new(s).monospace().color(col));
        };
        mono(ui, "┗━ ∑", Color32::GRAY);
        mono(ui, &format!("⏵ {}", c.running), state_color(BuildState::Running));
        mono(ui, "│", Color32::DARK_GRAY);
        mono(ui, &format!("✔ {}", c.done), state_color(BuildState::Done));
        if c.failed > 0 {
            mono(ui, "│", Color32::DARK_GRAY);
            mono(ui, &format!("✖ {}", c.failed), state_color(BuildState::Failed));
        }
        mono(ui, "│", Color32::DARK_GRAY);
        mono(ui, &format!("⏸ {}", c.waiting), Color32::GRAY);
        mono(ui, "│", Color32::DARK_GRAY);
        mono(ui, &format!("⏱ {elapsed}"), Color32::LIGHT_GRAY);

        if let Some(ok) = model.success {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (txt, col) = if ok {
                    ("done", state_color(BuildState::Done))
                } else {
                    ("failed", state_color(BuildState::Failed))
                };
                ui.label(RichText::new(txt).monospace().strong().color(col));
            });
        }
    });
}

fn tree_view(ui: &mut egui::Ui, model: &Model, command: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(command).monospace().strong());
    ui.separator();
    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for &id in &model.order {
                let Some(b) = model.builds.get(&id) else { continue };
                let col = state_color(b.state);
                let secs = b.elapsed_secs(Instant::now());
                let phase = b.phase.as_deref().unwrap_or("");
                let label = format!(
                    "{} {}  {}{}",
                    state_icon(b.state),
                    b.name,
                    if phase.is_empty() { String::new() } else { format!("[{phase}] ") },
                    fmt_duration(secs),
                );
                ui.label(RichText::new(label).monospace().color(col));
            }
            if model.order.is_empty() {
                ui.label(RichText::new("waiting for nix…").monospace().weak());
            }
        });
}

fn pane_grid(ui: &mut egui::Ui, model: &Model) {
    let panes = model.slot_builds();
    let n = panes.len().max(1);
    // Roughly square grid.
    let cols = (n as f32).sqrt().ceil() as usize;
    let rows = (n + cols - 1) / cols;

    let gap = 6.0;
    let avail = ui.available_rect_before_wrap();
    let cell_w = (avail.width() - gap * (cols as f32 - 1.0)) / cols as f32;
    let cell_h = (avail.height() - gap * (rows as f32 - 1.0)) / rows as f32;

    for idx in 0..n {
        let r = idx / cols;
        let c = idx % cols;
        let min = egui::pos2(
            avail.min.x + c as f32 * (cell_w + gap),
            avail.min.y + r as f32 * (cell_h + gap),
        );
        let rect = egui::Rect::from_min_size(min, egui::vec2(cell_w, cell_h));
        let build = panes.get(idx).copied().flatten();
        ui.allocate_ui_at_rect(rect, |ui| pane(ui, idx, build));
    }
}

fn pane(ui: &mut egui::Ui, slot: usize, build: Option<&Build>) {
    egui::Frame::group(ui.style())
        .fill(Color32::from_gray(16))
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ui.set_clip_rect(ui.max_rect());
            match build {
                None => {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new(format!("· slot {} idle ·", slot + 1))
                                .monospace()
                                .weak(),
                        );
                    });
                }
                Some(b) => {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(state_icon(b.state))
                                .monospace()
                                .color(state_color(b.state)),
                        );
                        ui.label(RichText::new(&b.name).monospace().strong());
                        if let Some(p) = &b.phase {
                            ui.label(RichText::new(format!("[{p}]")).monospace().weak());
                        }
                    });
                    ui.separator();
                    let row_h = ui.text_style_height(&egui::TextStyle::Monospace);
                    let total = b.log.len();
                    egui::ScrollArea::vertical()
                        .id_source(("log", b.id))
                        .auto_shrink([false, false])
                        .stick_to_bottom(true)
                        .show_rows(ui, row_h, total, |ui, range| {
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                            for i in range {
                                if let Some(line) = b.log.get(i) {
                                    ui.label(RichText::new(line).monospace());
                                }
                            }
                        });
                }
            }
        });
}
