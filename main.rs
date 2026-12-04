mod config;
mod ebb;
mod svg_loader;

use config::AppConfig;
use ebb::{
    list_serial_ports, spawn_ebb_worker, EbbCommand, EbbHandle, EbbStatus, PlotConfig, PlotLayer,
    PlotState,
};
use eframe::egui;
use svg_loader::{PlotDocument, Polyline};

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1140.0, 760.0]),
        ..Default::default()
    };
    eframe::run_native(
        "EggPlot .RS",
        options,
        Box::new(|_cc| Ok(Box::new(EggPlotApp::default()))),
    )
}

fn layer_color(idx: usize) -> egui::Color32 {
    const PALETTE: [egui::Color32; 6] = [
        egui::Color32::from_rgb(80, 210, 255),  // Cyan
        egui::Color32::from_rgb(255, 110, 120), // Coral Red
        egui::Color32::from_rgb(110, 235, 140), // Mint Green
        egui::Color32::from_rgb(255, 205, 85),  // Gold
        egui::Color32::from_rgb(205, 130, 255), // Violet
        egui::Color32::from_rgb(255, 155, 80),  // Orange
    ];
    PALETTE[idx % PALETTE.len()]
}

struct CanvasItem {
    name: String,
    doc: PlotDocument,
    scale: f64,
    offset_egg: f64,
    offset_pen: f64,
}

impl CanvasItem {
    fn to_step_polylines(&self, fit_to_egg: bool, max_pen_steps: f64) -> Vec<Polyline> {
        let base = if fit_to_egg {
            (3200.0_f64 / self.doc.width).min(max_pen_steps / self.doc.height)
        } else {
            1.0_f64
        };
        let s = base * self.scale;
        let half_w = self.doc.width * s * 0.5;
        let half_h = self.doc.height * s * 0.5;

        self.doc
            .polylines
            .iter()
            .map(|poly| {
                poly.iter()
                    .map(|pt| {
                        kurbo::Point::new(
                            pt.x * s - half_w + self.offset_egg,
                            pt.y * s - half_h + self.offset_pen,
                        )
                    })
                    .collect()
            })
            .collect()
    }
}

struct EggPlotApp {
    cfg: AppConfig,
    items: Vec<CanvasItem>,
    selected_idx: usize,
    error_msg: Option<String>,
    save_feedback: Option<String>,
    preview_sphere: bool,

    view_zoom: f32,
    view_pan: egui::Vec2,

    ebb: EbbHandle,
    ebb_status: EbbStatus,
    available_ports: Vec<String>,
}

impl Default for EggPlotApp {
    fn default() -> Self {
        let mut cfg = AppConfig::load();
        let ports = list_serial_ports();

        if cfg.last_port.is_empty() || !ports.contains(&cfg.last_port) {
            cfg.last_port = ports.first().cloned().unwrap_or_default();
        }

        Self {
            cfg,
            items: Vec::new(),
            selected_idx: 0,
            error_msg: None,
            save_feedback: None,
            preview_sphere: false,
            view_zoom: 1.0,
            view_pan: egui::Vec2::ZERO,
            ebb: spawn_ebb_worker(),
            ebb_status: EbbStatus::default(),
            available_ports: ports,
        }
    }
}

impl eframe::App for EggPlotApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let _ = self.cfg.save();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(new_status) = self.ebb.status_rx.try_recv() {
            self.ebb_status = new_status;
        }

        if self.ebb_status.plot_state != PlotState::Idle {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }

        let is_connected = self.ebb_status.connected_port.is_some();
        let is_idle = self.ebb_status.plot_state == PlotState::Idle;
        let is_pen_swap = self.ebb_status.plot_state == PlotState::PenSwap;
        let max_pen_steps = if self.cfg.sphere_mode {
            1000.0_f64
        } else {
            800.0_f64
        };

        egui::SidePanel::left("controls_panel")
            .min_width(295.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading("EggPlot Settings");
                    ui.separator();

                    // --- 1. Hardware Connection ---
                    ui.label(egui::RichText::new("1. Hardware Connection").strong());

                    ui.add_enabled_ui(is_idle, |ui| {
                        ui.horizontal(|ui| {
                            egui::ComboBox::from_id_salt("port_select")
                                .selected_text(if self.cfg.last_port.is_empty() {
                                    "No ports"
                                } else {
                                    &self.cfg.last_port
                                })
                                .width(140.0)
                                .show_ui(ui, |ui| {
                                    for p in &self.available_ports {
                                        ui.selectable_value(&mut self.cfg.last_port, p.clone(), p);
                                    }
                                });

                            if ui.button("🔄").on_hover_text("Refresh ports").clicked() {
                                self.available_ports = list_serial_ports();
                                if !self.available_ports.contains(&self.cfg.last_port) {
                                    self.cfg.last_port =
                                        self.available_ports.first().cloned().unwrap_or_default();
                                }
                            }

                            if is_connected {
                                if ui.button("Disconnect").clicked() {
                                    let _ = self.ebb.cmd_tx.send(EbbCommand::Disconnect);
                                }
                            } else if ui
                                .add_enabled(
                                    !self.cfg.last_port.is_empty(),
                                    egui::Button::new("Connect"),
                                )
                                .clicked()
                            {
                                let _ = self.cfg.save();
                                let _ = self
                                    .ebb
                                    .cmd_tx
                                    .send(EbbCommand::Connect(self.cfg.last_port.clone()));
                            }
                        });
                    });

                    ui.label(
                        egui::RichText::new(&self.ebb_status.firmware)
                            .small()
                            .color(if is_connected {
                                egui::Color32::LIGHT_GREEN
                            } else {
                                egui::Color32::GRAY
                            }),
                    );

                    if let Some(err) = &self.ebb_status.last_error {
                        ui.colored_label(egui::Color32::RED, err);
                    }

                    // --- 2. Pen Calibration & Manual Jog ---
                    ui.add_space(6.0);
                    ui.add_enabled_ui(is_connected && (is_idle || is_pen_swap), |ui| {
                        ui.label(egui::RichText::new("2. Pen & Motor Calibration").strong());

                        if ui
                            .add(
                                egui::Slider::new(&mut self.cfg.pen_up_pos, 6000..=32000)
                                    .text("Pen Up"),
                            )
                            .changed()
                        {
                            self.save_feedback = None;
                            let _ = self.ebb.cmd_tx.send(EbbCommand::PenUp {
                                pos: self.cfg.pen_up_pos,
                                delay_ms: 50,
                            });
                        }

                        if ui
                            .add(
                                egui::Slider::new(&mut self.cfg.pen_down_pos, 6000..=32000)
                                    .text("Pen Down"),
                            )
                            .changed()
                        {
                            self.save_feedback = None;
                            let _ = self.ebb.cmd_tx.send(EbbCommand::PenDown {
                                pos: self.cfg.pen_down_pos,
                                delay_ms: 50,
                            });
                        }

                        ui.horizontal(|ui| {
                            if ui.button("⬆ Raise Pen").clicked() {
                                let _ = self.ebb.cmd_tx.send(EbbCommand::PenUp {
                                    pos: self.cfg.pen_up_pos,
                                    delay_ms: self.cfg.pen_delay_ms,
                                });
                            }
                            if ui.button("⬇ Lower Pen").clicked() {
                                let _ = self.ebb.cmd_tx.send(EbbCommand::PenDown {
                                    pos: self.cfg.pen_down_pos,
                                    delay_ms: self.cfg.pen_delay_ms,
                                });
                            }
                        });
                    });

                    ui.add_enabled_ui(is_connected && is_idle, |ui| {
                        ui.add_space(4.0);
                        ui.add(
                            egui::Slider::new(&mut self.cfg.jog_step_size, 10..=800)
                                .text("Jog Steps"),
                        );

                        egui::Grid::new("jog_grid")
                            .spacing([6.0, 6.0])
                            .show(ui, |ui| {
                                ui.label("");
                                if ui.button("▲ Pen Up").clicked() {
                                    let _ = self.ebb.cmd_tx.send(EbbCommand::Jog {
                                        pen_steps: -self.cfg.jog_step_size,
                                        egg_steps: 0,
                                        duration_ms: 200,
                                    });
                                }
                                ui.label("");
                                ui.end_row();
                                if ui.button("◀ Egg CCW").clicked() {
                                    let _ = self.ebb.cmd_tx.send(EbbCommand::Jog {
                                        pen_steps: 0,
                                        egg_steps: -self.cfg.jog_step_size,
                                        duration_ms: 200,
                                    });
                                }
                                if ui
                                    .button("🔓 Free")
                                    .on_hover_text("Disable motors")
                                    .clicked()
                                {
                                    let _ = self.ebb.cmd_tx.send(EbbCommand::DisableMotors);
                                }
                                if ui.button("Egg CW ▶").clicked() {
                                    let _ = self.ebb.cmd_tx.send(EbbCommand::Jog {
                                        pen_steps: 0,
                                        egg_steps: self.cfg.jog_step_size,
                                        duration_ms: 200,
                                    });
                                }
                                ui.end_row();
                                ui.label("");
                                if ui.button("▼ Pen Down").clicked() {
                                    let _ = self.ebb.cmd_tx.send(EbbCommand::Jog {
                                        pen_steps: self.cfg.jog_step_size,
                                        egg_steps: 0,
                                        duration_ms: 200,
                                    });
                                }
                                ui.label("");
                                ui.end_row();
                            });
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(format!(
                                "Position: Egg {}, Pen {}",
                                self.ebb_status.pos_egg, self.ebb_status.pos_pen
                            ))
                            .small(),
                        );
                        ui.horizontal(|ui| {
                            if ui
                                .button("🎯 Set Home (0,0)")
                                .on_hover_text("Mark current pen position as center (0, 0)")
                                .clicked()
                            {
                                let _ = self.ebb.cmd_tx.send(EbbCommand::SetHome);
                            }
                            if ui
                                .button("🏠 Go Home")
                                .on_hover_text("Lift pen and return to (0, 0)")
                                .clicked()
                            {
                                let _ = self.ebb.cmd_tx.send(EbbCommand::GoHome {
                                    pen_up_pos: self.cfg.pen_up_pos,
                                    delay_ms: self.cfg.pen_delay_ms,
                                    speed: self.cfg.travel_speed,
                                });
                            }
                        });
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.button("💾 Save Calibration").clicked() {
                            match self.cfg.save() {
                                Ok(()) => self.save_feedback = Some("Saved!".into()),
                                Err(e) => self.save_feedback = Some(format!("Error: {e}")),
                            }
                        }
                        if let Some(msg) = &self.save_feedback {
                            ui.colored_label(egui::Color32::LIGHT_GREEN, msg);
                        }
                    });
                    ui.separator();
                    // --- 3. Multi-SVG Import & Color Layers ---
                    ui.add_enabled_ui(is_idle, |ui| {
                        ui.label(egui::RichText::new("3. Artwork & Color Layers").strong());
                        ui.horizontal(|ui| {
                            if ui
                                .button("📂 Open SVG...")
                                .on_hover_text("Replace workspace with a single SVG")
                                .clicked()
                            {
                                self.load_svg_dialog(true);
                            }
                            if ui
                                .button("➕ Add Color Layer...")
                                .on_hover_text(
                                    "Add another SVG layer (pauses between layers for pen swap)",
                                )
                                .clicked()
                            {
                                self.load_svg_dialog(false);
                            }
                        });
                        if let Some(err) = &self.error_msg {
                            ui.colored_label(egui::Color32::RED, format!("Error: {err}"));
                        }
                        if !self.items.is_empty() {
                            ui.add_space(4.0);
                            let mut remove_idx: Option<usize> = None;
                            for (idx, item) in self.items.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    let selected = idx == self.selected_idx;
                                    let swatch = layer_color(idx);
                                    ui.colored_label(swatch, "■");
                                    if ui
                                        .selectable_label(
                                            selected,
                                            format!("Layer {}: {}", idx + 1, item.name),
                                        )
                                        .clicked()
                                    {
                                        self.selected_idx = idx;
                                    }
                                    if ui.small_button("✖").on_hover_text("Remove layer").clicked()
                                    {
                                        remove_idx = Some(idx);
                                    }
                                });
                            }
                            if let Some(idx) = remove_idx {
                                self.items.remove(idx);
                                if self.selected_idx >= self.items.len() && !self.items.is_empty() {
                                    self.selected_idx = self.items.len() - 1;
                                }
                            }
                        }
                        ui.add_space(4.0);
                        ui.checkbox(&mut self.cfg.show_travel_moves, "Show pen-up travel moves");
                        ui.checkbox(
                            &mut self.cfg.sphere_mode,
                            "🎄 Ornament / Sphere Mode (3200×1000)",
                        );
                        ui.checkbox(&mut self.preview_sphere, "🔮 Preview on 3D Sphere");
                        ui.checkbox(&mut self.cfg.fit_to_egg, "Fit SVG to canvas");
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut self.cfg.mirror_x, "↔ Mirror Output X");
                            ui.checkbox(&mut self.cfg.mirror_y, "↕ Mirror Output Y");
                        });
                        let fit_to_egg = self.cfg.fit_to_egg;
                        if let Some(item) = self.items.get_mut(self.selected_idx) {
                            ui.add(
                                egui::Slider::new(&mut item.scale, 0.05..=4.0)
                                    .text("Selected Scale")
                                    .step_by(0.01),
                            );
                            let base_scale = if fit_to_egg {
                                (3200.0_f64 / item.doc.width).min(max_pen_steps / item.doc.height)
                            } else {
                                1.0_f64
                            };
                            let final_scale = base_scale * item.scale;
                            ui.label(
                                egui::RichText::new(format!(
                                    "Size: {:.0}×{:.0} steps | Offset: ({:.0}, {:.0})",
                                    item.doc.width * final_scale,
                                    item.doc.height * final_scale,
                                    item.offset_egg,
                                    item.offset_pen
                                ))
                                .small()
                                .color(egui::Color32::LIGHT_BLUE),
                            );
                        }
                        ui.horizontal(|ui| {
                            if ui
                                .button("⌖ Center Selected")
                                .on_hover_text("Reset selected SVG scale and center at (0, 0)")
                                .clicked()
                            {
                                if let Some(item) = self.items.get_mut(self.selected_idx) {
                                    item.scale = 1.0;
                                    item.offset_egg = 0.0;
                                    item.offset_pen = 0.0;
                                }
                            }
                            if ui
                                .button("🔍 Reset View")
                                .on_hover_text("Reset camera zoom & pan")
                                .clicked()
                            {
                                self.view_zoom = 1.0;
                                self.view_pan = egui::Vec2::ZERO;
                            }
                        });
                        let mut rebuild_needed = false;
                        rebuild_needed |= ui
                            .checkbox(&mut self.cfg.optimize_paths, "Optimize Path Order")
                            .changed();
                        rebuild_needed |= ui
                            .checkbox(&mut self.cfg.enable_hatch, "Hatch Fill")
                            .changed();
                        ui.add_enabled_ui(self.cfg.enable_hatch, |ui| {
                            rebuild_needed |= ui
                                .add(
                                    egui::Slider::new(&mut self.cfg.hatch_spacing, 0.5..=15.0)
                                        .text("Spacing")
                                        .step_by(0.1),
                                )
                                .changed();
                        });
                        if rebuild_needed {
                            for item in &mut self.items {
                                item.doc.rebuild_polylines(
                                    self.cfg.enable_hatch,
                                    self.cfg.hatch_spacing,
                                    self.cfg.optimize_paths,
                                );
                            }
                        }
                    });
                    ui.separator();
                    // --- 4. Plot Execution ---
                    ui.label(egui::RichText::new("4. Plot Execution").strong());
                    ui.add_enabled_ui(is_idle, |ui| {
                        ui.add(
                            egui::Slider::new(&mut self.cfg.draw_speed, 100.0..=1000.0)
                                .text("Draw (steps/s)"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.cfg.travel_speed, 200.0..=2000.0)
                                .text("Travel (steps/s)"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.cfg.pen_delay_ms, 50..=500)
                                .text("Pen Delay (ms)"),
                        );
                    });
                    if is_idle {
                        let can_start = is_connected && !self.items.is_empty();
                        if ui
                            .add_enabled(
                                can_start,
                                egui::Button::new(
                                    egui::RichText::new("▶ Start Plot").strong().size(15.0),
                                ),
                            )
                            .clicked()
                        {
                            let _ = self.cfg.save();
                            let half_pen = max_pen_steps * 0.5;
                            let mirror_x = self.cfg.mirror_x;
                            let mirror_y = self.cfg.mirror_y;
                            let layers: Vec<PlotLayer> = self
                                .items
                                .iter()
                                .map(|item| {
                                    let polys = item
                                        .to_step_polylines(self.cfg.fit_to_egg, max_pen_steps)
                                        .into_iter()
                                        .map(|poly| {
                                            poly.into_iter()
                                                .map(|pt| {
                                                    let px = if mirror_x { -pt.x } else { pt.x };
                                                    let py = if mirror_y { -pt.y } else { pt.y };
                                                    kurbo::Point::new(px + 1600.0, py + half_pen)
                                                })
                                                .collect()
                                        })
                                        .collect();
                                    PlotLayer {
                                        name: item.name.clone(),
                                        polylines: polys,
                                    }
                                })
                                .collect();
                            let _ = self.ebb.cmd_tx.send(EbbCommand::StartPlot(PlotConfig {
                                layers,
                                doc_width: 3200.0,
                                doc_height: max_pen_steps,
                                fit_to_egg: false,
                                art_scale: 1.0,
                                art_offset_egg: 0.0,
                                art_offset_pen: 0.0,
                                pen_up_pos: self.cfg.pen_up_pos,
                                pen_down_pos: self.cfg.pen_down_pos,
                                pen_delay_ms: self.cfg.pen_delay_ms,
                                draw_speed_steps_per_sec: self.cfg.draw_speed,
                                travel_speed_steps_per_sec: self.cfg.travel_speed,
                            }));
                        }
                    } else if is_pen_swap {
                        // Bright Pen-Swap Prompt Banner
                        egui::Frame::group(ui.style())
                            .fill(egui::Color32::from_rgb(65, 45, 15))
                            .show(ui, |ui| {
                                ui.colored_label(
                                    egui::Color32::from_rgb(255, 215, 90),
                                    egui::RichText::new(format!(
                                        "🖍 Swap Pen for Layer {}/{}",
                                        self.ebb_status.current_layer, self.ebb_status.total_layers
                                    ))
                                    .strong(),
                                );
                                ui.label(format!(
                                    "Next file: {}",
                                    self.ebb_status.active_layer_name
                                ));
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    if ui
                                        .button(egui::RichText::new("▶ Resume Next Color").strong())
                                        .clicked()
                                    {
                                        let _ = self.ebb.cmd_tx.send(EbbCommand::TogglePause);
                                    }
                                    if ui.button("⏹ Cancel").clicked() {
                                        let _ = self.ebb.cmd_tx.send(EbbCommand::CancelPlot);
                                    }
                                });
                            });
                    } else {
                        ui.label(
                            egui::RichText::new(format!(
                                "Layer {}/{}: {}",
                                self.ebb_status.current_layer,
                                self.ebb_status.total_layers,
                                self.ebb_status.active_layer_name
                            ))
                            .small(),
                        );
                        ui.horizontal(|ui| {
                            let pause_label = if self.ebb_status.plot_state == PlotState::Paused {
                                "▶ Resume"
                            } else {
                                "⏸ Pause"
                            };
                            if ui.button(pause_label).clicked() {
                                let _ = self.ebb.cmd_tx.send(EbbCommand::TogglePause);
                            }
                            if ui.button("⏹ Cancel").clicked() {
                                let _ = self.ebb.cmd_tx.send(EbbCommand::CancelPlot);
                            }
                        });
                        let progress = if self.ebb_status.total_paths > 0 {
                            self.ebb_status.current_path as f32 / self.ebb_status.total_paths as f32
                        } else {
                            0.0
                        };
                        ui.add(
                            egui::ProgressBar::new(progress)
                                .text(format!(
                                    "Path {} / {}",
                                    self.ebb_status.current_path, self.ebb_status.total_paths
                                ))
                                .animate(self.ebb_status.plot_state == PlotState::Plotting),
                        );
                    }
                });
            });
        egui::CentralPanel::default().show(ctx, |ui| {
            self.draw_canvas(ui, is_idle, max_pen_steps);
        });
    }
}
impl EggPlotApp {
    fn load_svg_dialog(&mut self, replace_existing: bool) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("SVG Files", &["svg"])
            .pick_file()
        {
            match PlotDocument::from_file(
                &path,
                self.cfg.enable_hatch,
                self.cfg.hatch_spacing,
                self.cfg.optimize_paths,
            ) {
                Ok(doc) => {
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("SVG")
                        .to_string();
                    let item = CanvasItem {
                        name,
                        doc,
                        scale: 1.0,
                        offset_egg: 0.0,
                        offset_pen: 0.0,
                    };
                    if replace_existing {
                        self.items.clear();
                    }
                    self.items.push(item);
                    self.selected_idx = self.items.len() - 1;
                    self.error_msg = None;
                }
                Err(e) => self.error_msg = Some(e),
            }
        }
    }
    fn draw_canvas(&mut self, ui: &mut egui::Ui, is_idle: bool, max_pen_steps: f64) {
        let available = ui.available_size();
        let (viewport_rect, response) =
            ui.allocate_exact_size(available, egui::Sense::click_and_drag());
        let painter = ui.painter_at(viewport_rect);
        painter.rect_filled(viewport_rect, 0.0, egui::Color32::from_gray(18));
        let max_pen_f32 = max_pen_steps as f32;
        let base_px_per_step = ((viewport_rect.width() - 40.0) / 3200.0_f32)
            .min((viewport_rect.height() - 40.0) / max_pen_f32)
            .max(0.05_f32);
        let px_per_step = base_px_per_step * self.view_zoom;
        if response.hovered() {
            let scroll_delta = ui.input(|i| i.raw_scroll_delta.y);
            let ctrl_held = ui.input(|i| i.modifiers.ctrl);
            if scroll_delta.abs() > 0.0 {
                if ctrl_held {
                    let factor = if scroll_delta > 0.0 {
                        1.12_f32
                    } else {
                        0.89_f32
                    };
                    self.view_zoom = (self.view_zoom * factor).clamp(0.25_f32, 8.0_f32);
                } else if is_idle {
                    if let Some(item) = self.items.get_mut(self.selected_idx) {
                        let step = if scroll_delta > 0.0 {
                            0.05_f64
                        } else {
                            -0.05_f64
                        };
                        item.scale = ((item.scale + step) * 100.0).round() / 100.0;
                        item.scale = item.scale.clamp(0.05_f64, 4.0_f64);
                    }
                }
            }
        }
        let shift_held = ui.input(|i| i.modifiers.shift);
        if response.dragged_by(egui::PointerButton::Middle)
            || (shift_held && response.dragged_by(egui::PointerButton::Primary))
        {
            self.view_pan += response.drag_delta();
        } else if is_idle && response.dragged_by(egui::PointerButton::Primary) {
            if let Some(item) = self.items.get_mut(self.selected_idx) {
                let delta = response.drag_delta();
                item.offset_egg += (delta.x / px_per_step) as f64;
                item.offset_pen += (delta.y / px_per_step) as f64;
            }
        }
        let egg_center = viewport_rect.center() + self.view_pan;
        // --- Optional 3D Ornament Sphere Preview ---
        if self.preview_sphere {
            let r = (viewport_rect.height() * 0.42_f32).min(viewport_rect.width() * 0.35_f32)
                * self.view_zoom;
            painter.circle_filled(egg_center, r, egui::Color32::from_gray(30));
            painter.circle_stroke(
                egg_center,
                r,
                egui::Stroke::new(1.5_f32, egui::Color32::from_gray(110)),
            );
            painter.line_segment(
                [
                    egui::pos2(egg_center.x - r, egg_center.y),
                    egui::pos2(egg_center.x + r, egg_center.y),
                ],
                egui::Stroke::new(1.0_f32, egui::Color32::from_gray(55)),
            );
            painter.line_segment(
                [
                    egui::pos2(egg_center.x, egg_center.y - r),
                    egui::pos2(egg_center.x, egg_center.y + r),
                ],
                egui::Stroke::new(1.0_f32, egui::Color32::from_gray(55)),
            );
            let half_lat_steps = max_pen_f32 * 0.5;
            let project_sphere = |step_x: f32, step_y: f32| -> Option<egui::Pos2> {
                let lon = (step_x / 1600.0_f32) * std::f32::consts::PI;
                let lat = (step_y / half_lat_steps).clamp(-1.0, 1.0)
                    * (std::f32::consts::FRAC_PI_2 * 0.92);
                let z = lat.cos() * lon.cos();
                if z < -0.02 {
                    return None;
                }
                let x = r * lat.cos() * lon.sin();
                let y = r * lat.sin();
                Some(egui::pos2(egg_center.x + x, egg_center.y + y))
            };
            for (item_idx, item) in self.items.iter().enumerate() {
                let step_polys = item.to_step_polylines(self.cfg.fit_to_egg, max_pen_steps);
                let color = layer_color(item_idx);
                for poly in step_polys {
                    for seg in poly.windows(2) {
                        if let (Some(p1), Some(p2)) = (
                            project_sphere(seg[0].x as f32, seg[0].y as f32),
                            project_sphere(seg[1].x as f32, seg[1].y as f32),
                        ) {
                            painter.line_segment([p1, p2], egui::Stroke::new(1.6_f32, color));
                        }
                    }
                }
            }
            painter.text(
                viewport_rect.left_bottom() + egui::vec2(10.0, -8.0),
                egui::Align2::LEFT_BOTTOM,
                "3D Ornament Preview (Drag to reposition selected layer on globe)",
                egui::FontId::proportional(12.0),
                egui::Color32::from_gray(130),
            );
            return;
        }
        // --- Standard Flat Unwrapped Workspace View ---
        let egg_rect = egui::Rect::from_center_size(
            egg_center,
            egui::vec2(3200.0 * px_per_step, max_pen_f32 * px_per_step),
        );
        painter.rect_filled(egg_rect, 4.0, egui::Color32::from_gray(28));
        painter.rect_stroke(
            egg_rect,
            4.0,
            egui::Stroke::new(1.5_f32, egui::Color32::from_gray(95)),
            egui::StrokeKind::Inside,
        );
        let axis_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_gray(55));
        painter.line_segment(
            [
                egui::pos2(egg_rect.left(), egg_center.y),
                egui::pos2(egg_rect.right(), egg_center.y),
            ],
            axis_stroke,
        );
        painter.line_segment(
            [
                egui::pos2(egg_center.x, egg_rect.top()),
                egui::pos2(egg_center.x, egg_rect.bottom()),
            ],
            axis_stroke,
        );
        painter.text(
viewport_rect.left_bottom() + egui::vec2(10.0, -8.0),
egui::Align2::LEFT_BOTTOM,
"Drag: Move Selected  |  Scroll: Scale Selected  |  Ctrl+Scroll: Zoom View  |  Middle/Shift+Drag: Pan View",
egui::FontId::proportional(12.0),
egui::Color32::from_gray(120),
);
        if self.items.is_empty() {
            painter.text(
                egg_center,
                egui::Align2::CENTER_CENTER,
                "Open or Add Color Layer SVGs to position on EggPlot",
                egui::FontId::proportional(16.0),
                egui::Color32::GRAY,
            );
            return;
        }
        let mut last_end: Option<egui::Pos2> = None;
        let mut global_path_idx: usize = 0;
        let active_path = if self.ebb_status.plot_state != PlotState::Idle {
            Some(self.ebb_status.current_path)
        } else {
            None
        };
        for (item_idx, item) in self.items.iter().enumerate() {
            let is_selected = item_idx == self.selected_idx;
            let base_scale = if self.cfg.fit_to_egg {
                (3200.0_f64 / item.doc.width).min(max_pen_steps / item.doc.height)
            } else {
                1.0_f64
            };
            let final_scale = base_scale * item.scale;
            let half_w = (item.doc.width * final_scale) * 0.5;
            let half_h = (item.doc.height * final_scale) * 0.5;
            let to_screen = |pt: kurbo::Point| -> egui::Pos2 {
                let step_x = (pt.x * final_scale - half_w + item.offset_egg) as f32;
                let step_y = (pt.y * final_scale - half_h + item.offset_pen) as f32;
                egui::pos2(
                    egg_center.x + step_x * px_per_step,
                    egg_center.y + step_y * px_per_step,
                )
            };
            let art_top_left = to_screen(kurbo::Point::new(0.0, 0.0));
            let art_bot_right = to_screen(kurbo::Point::new(item.doc.width, item.doc.height));
            let art_rect = egui::Rect::from_two_pos(art_top_left, art_bot_right);
            let out_of_bounds = art_rect.top() < egg_rect.top() - 1.0
                || art_rect.bottom() > egg_rect.bottom() + 1.0;
            if is_selected || out_of_bounds {
                let box_color = if out_of_bounds {
                    egui::Color32::from_rgba_unmultiplied(255, 80, 80, 160)
                } else {
                    egui::Color32::from_rgba_unmultiplied(120, 200, 255, 95)
                };
                painter.rect_stroke(
                    art_rect,
                    0.0,
                    egui::Stroke::new(1.0_f32, box_color),
                    egui::StrokeKind::Outside,
                );
            }
            let base_color = layer_color(item_idx);
            for polyline in &item.doc.polylines {
                if polyline.len() < 2 {
                    continue;
                }
                global_path_idx += 1;

                let screen_pts: Vec<egui::Pos2> = polyline.iter().map(|&p| to_screen(p)).collect();

                if self.cfg.show_travel_moves {
                    if let (Some(prev), Some(&start)) = (last_end, screen_pts.first()) {
                        painter.line_segment(
                            [prev, start],
                            egui::Stroke::new(
                                0.8_f32,
                                egui::Color32::from_rgba_unmultiplied(220, 70, 70, 110),
                            ),
                        );
                    }
                }
                let stroke_color = match active_path {
                    Some(cur) if global_path_idx < cur => egui::Color32::from_rgb(90, 230, 130),
                    Some(cur) if global_path_idx == cur => egui::Color32::from_rgb(255, 220, 80),
                    _ => base_color,
                };
                painter.add(egui::Shape::line(
                    screen_pts.clone(),
                    egui::Stroke::new(1.5_f32, stroke_color),
                ));
                last_end = screen_pts.last().copied();
            }
        }
    }
}
