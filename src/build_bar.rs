//! Phone-first building (iosStudios 2.0): a floating Build Bar at the
//! bottom of the 3D view on touch screens, in Edit mode.
//!
//! - A "+" quick-build menu: Part, Wedge, Corner Wedge, Ball, Cylinder,
//!   Model, SpawnLocation, Script — the Home tab's Part menu and Insert
//!   Object's common picks, one tap away.
//! - With a selection: Move / Rotate / Scale tools, nudge pad (±X ±Y ±Z by
//!   the snap increment, like Studio's arrow-key nudge with Move snapping),
//!   duplicate, delete, group, anchor toggle.
//! - A snap chip that cycles Studio's common increments (off, 1, 0.5, 0.25
//!   studs with 90° / 45° / 15° rotation).
//! - Undo / redo, and Procreate-style finger taps anywhere in the view: two
//!   fingers undo, three redo.

use std::time::{Duration, Instant};

use egui::{CornerRadius, Pos2, RichText, Stroke, Vec2};
use rbx_dom_weak::types::Variant;
use rbx_dom_weak::{ustr, InstanceBuilder};

use crate::app::{Editor, Tool};
use rustudio_render::render::MeshKind;
use crate::studio_ui::theme;

/// Snap presets the chip cycles: (move studs, rotate degrees); None = off.
const SNAPS: &[Option<(f32, f32)>] = &[Some((1.0, 90.0)), Some((0.5, 45.0)), Some((0.25, 15.0)), None];
/// A multi-finger tap: all fingers up within this, moved less than TAP_SLOP.
const TAP_TIME: Duration = Duration::from_millis(300);
const TAP_SLOP: f32 = 14.0;

#[derive(Default)]
pub struct BuildBar {
    pub plus_open: bool,
    pub nudge_open: bool,
    taps: TapTracker,
}

#[derive(Default)]
struct TapTracker {
    start: Option<Instant>,
    down: std::collections::HashMap<u64, Pos2>,
    max_fingers: usize,
    moved: bool,
}

impl TapTracker {
    /// Feeds this frame's touches; Some(n) when an n-finger tap finished.
    fn feed(&mut self, ctx: &egui::Context) -> Option<usize> {
        let mut done = None;
        ctx.input(|i| {
            for e in &i.events {
                if let egui::Event::Touch { id, phase, pos, .. } = e {
                    match phase {
                        egui::TouchPhase::Start => {
                            if self.down.is_empty() {
                                self.start = Some(Instant::now());
                                self.max_fingers = 0;
                                self.moved = false;
                            }
                            self.down.insert(id.0, *pos);
                            self.max_fingers = self.max_fingers.max(self.down.len());
                        }
                        egui::TouchPhase::Move => {
                            if let Some(p0) = self.down.get(&id.0) {
                                if p0.distance(*pos) > TAP_SLOP {
                                    self.moved = true;
                                }
                            }
                        }
                        egui::TouchPhase::End | egui::TouchPhase::Cancel => {
                            self.down.remove(&id.0);
                            if self.down.is_empty() {
                                let quick = self.start.is_some_and(|s| s.elapsed() <= TAP_TIME);
                                if quick && !self.moved && self.max_fingers >= 2 && *phase == egui::TouchPhase::End {
                                    done = Some(self.max_fingers);
                                }
                                self.start = None;
                            }
                        }
                    }
                }
            }
        });
        done
    }
}

impl Editor {
    pub fn build_bar(&mut self, ctx: &egui::Context) {
        if !cfg!(any(target_os = "ios", target_os = "android")) || self.game.play.is_some() {
            return;
        }
        // Finger taps over the 3D view: 2 = undo, 3 = redo.
        if let Some(n) = self.build.taps.feed(ctx) {
            let over_view = ctx.input(|i| i.pointer.latest_pos()).is_none_or(|p| self.game.viewport_rect.contains(p));
            if over_view {
                match n {
                    2 => self.run_action("undo"),
                    3 => self.run_action("redo"),
                    _ => {}
                }
            }
        }
        let view = self.game.viewport_rect;
        if view.width() < 200.0 {
            return;
        }
        let t = theme::current();
        let has_sel = !self.game.doc.selection.is_empty();
        egui::Area::new(egui::Id::new("ios_build_bar"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(Pos2::new(view.center().x, view.max.y - 12.0))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(t.popup_bg.gamma_multiply(0.96))
                    .stroke(Stroke::new(1.0, t.border))
                    .corner_radius(CornerRadius::same(22))
                    .inner_margin(egui::Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        if self.build.plus_open {
                            self.build_plus_row(ui);
                            ui.add_space(4.0);
                        }
                        if self.build.nudge_open && has_sel {
                            self.build_nudge_row(ui);
                            ui.add_space(4.0);
                        }
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if pill(ui, "+", self.build.plus_open, &t, "Insert a part, model, spawn or script").clicked() {
                                self.build.plus_open = !self.build.plus_open;
                            }
                            sep(ui, &t);
                            for (tool, label, tip) in [(Tool::Select, "Select", "Select tool"), (Tool::Move, "Move", "Move tool"), (Tool::Rotate, "Rotate", "Rotate tool"), (Tool::Scale, "Scale", "Scale tool")] {
                                if pill(ui, label, self.tool == tool, &t, tip).clicked() {
                                    self.run_action(match tool {
                                        Tool::Move => "tool_move",
                                        Tool::Rotate => "tool_rotate",
                                        Tool::Scale => "tool_scale",
                                        _ => "tool_select",
                                    });
                                }
                            }
                            sep(ui, &t);
                            let snap = if self.game.snap_move { format!("Snap {}", trim(self.game.move_inc)) } else { "Snap off".into() };
                            if pill(ui, &snap, self.game.snap_move, &t, "Cycle snapping: 1 / 0.5 / 0.25 studs, off").clicked() {
                                self.cycle_snap();
                            }
                            if has_sel {
                                sep(ui, &t);
                                if pill(ui, "Nudge", self.build.nudge_open, &t, "Step the selection by the snap increment").clicked() {
                                    self.build.nudge_open = !self.build.nudge_open;
                                }
                                if pill(ui, "Dup", false, &t, "Duplicate").clicked() {
                                    self.run_action("duplicate");
                                }
                                if pill(ui, "Group", false, &t, "Group into a Model").clicked() {
                                    self.run_action("group");
                                }
                                let anchored = self.selection_anchored();
                                if pill(ui, if anchored { "Anchored" } else { "Anchor" }, anchored, &t, "Toggle Anchored").clicked() {
                                    self.set_selection_anchored(!anchored);
                                }
                                if danger_pill(ui, "Delete", &t).clicked() {
                                    self.run_action("delete");
                                }
                            }
                            sep(ui, &t);
                            if pill(ui, "↶", false, &t, "Undo (or tap with two fingers)").clicked() {
                                self.run_action("undo");
                            }
                            if pill(ui, "↷", false, &t, "Redo (or tap with three fingers)").clicked() {
                                self.run_action("redo");
                            }
                        });
                    });
            });
    }

    fn build_plus_row(&mut self, ui: &mut egui::Ui) {
        let t = theme::current();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
            let parts = [("Part", MeshKind::Block), ("Wedge", MeshKind::Wedge), ("Corner", MeshKind::CornerWedge), ("Ball", MeshKind::Ball), ("Cylinder", MeshKind::Cylinder)];
            for (label, mesh) in parts {
                if pill(ui, label, false, &t, "Insert at the camera's focus").clicked() {
                    self.insert_part(mesh);
                    self.build.plus_open = false;
                }
            }
            for (label, class) in [("Model", "Model"), ("Spawn", "SpawnLocation"), ("Script", "Script"), ("Light", "PointLight")] {
                if pill(ui, label, false, &t, class).clicked() {
                    self.quick_insert(class);
                    self.build.plus_open = false;
                }
            }
        });
    }

    fn build_nudge_row(&mut self, ui: &mut egui::Ui) {
        let t = theme::current();
        let step = if self.game.snap_move { self.game.move_inc } else { 1.0 };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (label, d) in [
                ("−X", [-step, 0.0, 0.0]),
                ("+X", [step, 0.0, 0.0]),
                ("−Y", [0.0, -step, 0.0]),
                ("+Y", [0.0, step, 0.0]),
                ("−Z", [0.0, 0.0, -step]),
                ("+Z", [0.0, 0.0, step]),
            ] {
                if pill(ui, label, false, &t, "Nudge").clicked() {
                    self.nudge_selection(d);
                }
            }
            ui.label(RichText::new(format!("{} st", trim(step))).small().color(t.text_dim));
        });
    }

    fn cycle_snap(&mut self) {
        let cur = if self.game.snap_move { SNAPS.iter().position(|s| s.is_some_and(|(m, _)| (m - self.game.move_inc).abs() < 1e-4)) } else { Some(SNAPS.len() - 1) };
        let next = SNAPS[(cur.map_or(0, |i| i + 1)) % SNAPS.len()];
        match next {
            Some((m, r)) => {
                self.game.snap_move = true;
                self.game.move_inc = m;
                self.game.rotate_inc = r;
            }
            None => self.game.snap_move = false,
        }
    }

    fn build_parts(&self) -> Vec<rbx_dom_weak::types::Ref> {
        let mut out = Vec::new();
        for r in self.game.doc.selection.clone() {
            out.extend(self.collect_baseparts(r, true));
        }
        out
    }

    fn selection_anchored(&self) -> bool {
        let parts = self.build_parts();
        !parts.is_empty() && parts.iter().all(|r| matches!(self.game.doc.prop(*r, "Anchored"), Some(Variant::Bool(true))))
    }

    fn set_selection_anchored(&mut self, v: bool) {
        let edits: Vec<_> = self.build_parts().into_iter().map(|p| (p, ustr("Anchored"), Variant::Bool(v))).collect();
        if !edits.is_empty() {
            self.game.doc.set_props(if v { "Anchor" } else { "Unanchor" }, edits, None);
        }
    }

    fn nudge_selection(&mut self, d: [f32; 3]) {
        let d = glam::Vec3::from(d);
        let mut edits = Vec::new();
        for p in self.build_parts() {
            let mut xf = self.part_xform(p);
            xf.pos += d;
            edits.push((p, ustr("CFrame"), Variant::CFrame(xf.to_cframe())));
        }
        if !edits.is_empty() {
            self.game.doc.set_props("Nudge", edits, None);
        }
    }

    fn quick_insert(&mut self, class: &str) {
        let sel = self.game.doc.selection.first().copied();
        let parent = match class {
            // A light goes in the selected part, like Studio's Insert Object.
            "PointLight" => match sel.filter(|r| self.game.doc.dom.get_by_ref(*r).is_some_and(|i| rustudio_core::doc::is_a(i.class.as_str(), "BasePart"))) {
                Some(r) => r,
                None => {
                    self.info("Select a part first: the light goes inside it.");
                    return;
                }
            },
            "Script" => sel.unwrap_or_else(|| self.game.doc.default_parent()),
            _ => self.game.doc.default_parent(),
        };
        let mut b = InstanceBuilder::new(class);
        if class == "SpawnLocation" {
            let focus = self.game.cam.focus;
            b.add_property(ustr("Anchored"), Variant::Bool(true));
            b.add_property(ustr("Size"), Variant::Vector3(rbx_dom_weak::types::Vector3::new(12.0, 1.0, 12.0)));
            b.add_property(
                ustr("CFrame"),
                Variant::CFrame(rbx_dom_weak::types::CFrame::new(
                    rbx_dom_weak::types::Vector3::new(focus.x, focus.y.max(0.5), focus.z),
                    rbx_dom_weak::types::Matrix3::identity(),
                )),
            );
        }
        let r = self.game.doc.insert(parent, b);
        self.game.doc.selection = vec![r];
    }
}

fn trim(v: f32) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn pill(ui: &mut egui::Ui, label: &str, on: bool, t: &crate::studio_ui::theme::ThemePalette, tip: &str) -> egui::Response {
    let b = egui::Button::new(RichText::new(label).size(14.0).color(if on { t.text_on_accent } else { t.text }))
        .fill(if on { t.accent } else { t.pill_bg })
        .corner_radius(CornerRadius::same(16))
        .min_size(Vec2::new(40.0, 36.0));
    ui.add(b).on_hover_text(tip)
}

fn danger_pill(ui: &mut egui::Ui, label: &str, t: &crate::studio_ui::theme::ThemePalette) -> egui::Response {
    let b = egui::Button::new(RichText::new(label).size(14.0).color(t.danger)).fill(t.pill_bg).corner_radius(CornerRadius::same(16)).min_size(Vec2::new(40.0, 36.0));
    ui.add(b)
}

fn sep(ui: &mut egui::Ui, t: &crate::studio_ui::theme::ThemePalette) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(1.0, 26.0), egui::Sense::hover());
    ui.painter().rect_filled(r, 0.0, t.border);
}
