//! The AI chat's top-bar button and window.

use egui::{Color32, CornerRadius, Margin, RichText, Sense, Stroke, StrokeKind, Vec2};

use super::{Item, ToolState, MODELS};
use crate::app::Editor;

const SUGGESTIONS: &[&str] = &[
    "Build a night city street with lamps and a road",
    "Make it night with fog and orange streetlights",
    "Check every script for errors",
    "Add a spawn area with a garage",
];

impl Editor {
    /// Top bar: the AI button (left of MCP).
    pub fn ai_top_button(&mut self, ui: &mut egui::Ui) {
        let t = crate::studio_ui::theme::current();
        let (r, resp) = ui.allocate_exact_size(Vec2::new(46.0, 24.0), Sense::click());
        let active = self.ai.open;
        let fill = if active {
            t.accent
        } else if resp.hovered() {
            t.accent_soft
        } else {
            t.pill_bg
        };
        ui.painter().rect_filled(r, 12.0, fill);
        if !active {
            ui.painter().rect_stroke(r, 12.0, Stroke::new(1.0, t.accent), StrokeKind::Inside);
        }
        let col = if active { t.text_on_accent } else { t.text };
        // A small spark before the label.
        let c = egui::pos2(r.min.x + 12.0, r.center().y);
        for (dx, dy) in [(0.0, -5.0), (0.0, 5.0), (-5.0, 0.0), (5.0, 0.0)] {
            ui.painter().line_segment([c, c + Vec2::new(dx, dy)], Stroke::new(1.6, if active { col } else { t.accent_secondary }));
        }
        ui.painter().text(egui::pos2(r.min.x + 20.0, r.center().y), egui::Align2::LEFT_CENTER, "AI", egui::FontId::proportional(12.5), col);
        if self.ai.busy() {
            ui.painter().circle_filled(egui::pos2(r.max.x - 5.0, r.min.y + 5.0), 3.5, t.accent_secondary);
        }
        self.ui_rects.insert("ai.button", r);
        if resp.on_hover_text("AI Build: ask Claude to build in this place").clicked() {
            self.ai.open = !self.ai.open;
        }
    }

    /// The chat window; also takes in the worker's progress every frame.
    pub fn ai_window(&mut self, ctx: &egui::Context) {
        if self.ai.poll() {
            ctx.request_repaint();
        }
        if self.ai.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        if !self.ai.open {
            return;
        }
        let t = crate::studio_ui::theme::current();
        let screen = ctx.content_rect();
        let w = (screen.width() - 16.0).min(460.0);
        let h = (screen.height() - 70.0).max(300.0);
        let mut open = true;
        egui::Window::new(RichText::new("AI Build").strong())
            .id(egui::Id::new("ai_chat_window"))
            .order(egui::Order::Foreground)
            .open(&mut open)
            .anchor(egui::Align2::RIGHT_TOP, Vec2::new(-8.0, 52.0))
            .fixed_size(Vec2::new(w, h))
            .collapsible(false)
            .frame(
                egui::Frame::window(&ctx.global_style())
                    .fill(t.panel)
                    .stroke(Stroke::new(1.0, t.border))
                    .corner_radius(CornerRadius::same(16))
                    .inner_margin(Margin::same(12)),
            )
            .show(ctx, |ui| self.ai_body(ui, h));
        self.ai.open = open;
    }

    fn ai_body(&mut self, ui: &mut egui::Ui, h: f32) {
        let t = crate::studio_ui::theme::current();
        // Header: model, new chat, key.
        ui.horizontal(|ui| {
            let label = MODELS.iter().find(|(id, _)| *id == self.ai.model).map(|(_, l)| *l).unwrap_or("Model");
            let mut pick = None;
            egui::ComboBox::from_id_salt("ai_model").selected_text(label).width(170.0).show_ui(ui, |ui| {
                for (id, l) in MODELS {
                    if ui.selectable_label(self.ai.model == *id, *l).clicked() {
                        pick = Some(*id);
                    }
                }
            });
            if let Some(m) = pick {
                self.ai.set_model(m);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Key").on_hover_text("Your Anthropic API key").clicked() {
                    self.ai.editing_key = !self.ai.editing_key;
                    self.ai.key_draft.clear();
                }
                if ui.small_button("New chat").clicked() {
                    self.ai.new_chat();
                }
            });
        });
        ui.add_space(6.0);

        if self.ai.editing_key || !self.ai.has_key() {
            self.ai_key_card(ui);
            return;
        }

        let footer = 92.0;
        let body_h = (h - footer - 40.0).max(120.0);
        egui::ScrollArea::vertical()
            .id_salt("ai_scroll")
            .max_height(body_h)
            .min_scrolled_height(body_h)
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.ai.items.is_empty() {
                    ui.add_space(12.0);
                    ui.label(RichText::new("What should we build?").size(18.0).strong().color(t.text));
                    ui.label(RichText::new("Claude works right in this place: it can add parts, write scripts, light the scene, check for errors and save.").color(t.text_muted));
                    ui.add_space(10.0);
                    for s in SUGGESTIONS {
                        let b = egui::Button::new(RichText::new(*s).color(t.text))
                            .fill(t.card)
                            .stroke(Stroke::new(1.0, t.border))
                            .corner_radius(CornerRadius::same(12))
                            .min_size(Vec2::new(ui.available_width(), 34.0));
                        if ui.add(b).clicked() {
                            self.ai.input = s.to_string();
                        }
                        ui.add_space(4.0);
                    }
                }
                for item in &self.ai.items {
                    ai_item(ui, item, &t);
                    ui.add_space(6.0);
                }
                if self.ai.busy() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Claude is working…").color(t.text_muted));
                    });
                }
            });

        ui.add_space(6.0);
        ui.separator();
        ui.horizontal(|ui| {
            let send_w = 64.0;
            let edit = egui::TextEdit::multiline(&mut self.ai.input)
                .hint_text("Ask Claude to build something…")
                .desired_rows(2)
                .desired_width(ui.available_width() - send_w - 8.0)
                .margin(Margin::same(8));
            let resp = ui.add(edit);
            let enter = resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.command);
            if self.ai.busy() {
                let b = egui::Button::new(RichText::new("Stop").color(t.text_on_accent)).fill(t.danger).corner_radius(CornerRadius::same(12)).min_size(Vec2::new(send_w, 44.0));
                if ui.add(b).clicked() {
                    self.ai.stop();
                }
            } else {
                let b = egui::Button::new(RichText::new("Send").strong().color(t.text_on_accent)).fill(t.accent).corner_radius(CornerRadius::same(12)).min_size(Vec2::new(send_w, 44.0));
                if ui.add(b).clicked() || enter {
                    let text = std::mem::take(&mut self.ai.input);
                    let jobs = self.mcp.local_sender();
                    self.ai.send(text, jobs);
                }
            }
        });
        let (i, o) = self.ai.tokens;
        if i + o > 0 {
            ui.label(RichText::new(format!("Tokens this chat: {} in · {} out", i, o)).small().color(t.text_dim));
        }
    }

    fn ai_key_card(&mut self, ui: &mut egui::Ui) {
        let t = crate::studio_ui::theme::current();
        egui::Frame::new().fill(t.card).stroke(Stroke::new(1.0, t.border)).corner_radius(CornerRadius::same(12)).inner_margin(Margin::same(12)).show(ui, |ui| {
            ui.label(RichText::new("Connect Claude").size(16.0).strong());
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "Paste an Anthropic API key (console.anthropic.com > API Keys). It stays on this phone and is only sent to api.anthropic.com. Usage is billed to that account.",
                )
                .color(t.text_muted),
            );
            ui.add_space(8.0);
            ui.add(egui::TextEdit::singleline(&mut self.ai.key_draft).password(true).hint_text("sk-ant-…").desired_width(f32::INFINITY));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let ok = self.ai.key_draft.trim().starts_with("sk-");
                let save = egui::Button::new(RichText::new("Save key").color(t.text_on_accent)).fill(if ok { t.accent } else { t.pill_bg }).corner_radius(CornerRadius::same(10));
                if ui.add_enabled(ok, save).clicked() {
                    let k = std::mem::take(&mut self.ai.key_draft);
                    self.ai.set_key(&k);
                    self.ai.editing_key = false;
                }
                if self.ai.has_key() {
                    if ui.button("Cancel").clicked() {
                        self.ai.editing_key = false;
                    }
                    if ui.button(RichText::new("Remove key").color(t.danger)).clicked() {
                        self.ai.set_key("");
                        self.ai.editing_key = false;
                    }
                }
            });
        });
    }
}

fn ai_item(ui: &mut egui::Ui, item: &Item, t: &crate::studio_ui::theme::ThemePalette) {
    let max_w = ui.available_width() * 0.86;
    match item {
        Item::User(text) => {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                egui::Frame::new().fill(t.accent).corner_radius(CornerRadius::same(14)).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                    ui.set_max_width(max_w);
                    ui.label(RichText::new(text).color(t.text_on_accent));
                });
            });
        }
        Item::Assistant(text) => {
            egui::Frame::new().fill(t.card).stroke(Stroke::new(1.0, t.border_subtle)).corner_radius(CornerRadius::same(14)).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                ui.set_max_width(max_w);
                ui.label(RichText::new(text).color(t.text));
            });
        }
        Item::Tool { name, detail, state, .. } => {
            ui.horizontal(|ui| {
                let (col, mark) = match state {
                    ToolState::Running => (t.accent_secondary, "…"),
                    ToolState::Ok => (t.success, "✓"),
                    ToolState::Failed => (t.danger, "✕"),
                };
                let (r, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 3.5, col);
                let mut line = name.replace('_', " ");
                if !detail.is_empty() {
                    line.push_str(" · ");
                    line.push_str(detail);
                }
                ui.label(RichText::new(line).small().color(t.text_muted));
                ui.label(RichText::new(mark).small().color(col));
            });
        }
        Item::Note(text) => {
            ui.label(RichText::new(text).small().italics().color(t.text_dim));
        }
        Item::Error(text) => {
            egui::Frame::new().fill(Color32::from_rgba_unmultiplied(t.danger.r(), t.danger.g(), t.danger.b(), 28)).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(10, 6)).show(ui, |ui| {
                ui.set_max_width(max_w);
                ui.label(RichText::new(text).color(t.danger));
            });
        }
    }
}
