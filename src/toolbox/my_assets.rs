//! Toolbox › My Assets: the person's own files in Files › iosStudios ›
//! Assets (models, 3D files, sounds and images, including ones Claude
//! makes and drops in with write_file), ready to insert. An iosStudios 2.0
//! feature.

use std::path::{Path, PathBuf};

use egui::{CornerRadius, RichText, Stroke, Vec2};
use rbx_dom_weak::{ustr, InstanceBuilder};
use serde_json::json;

use crate::app::Editor;
use crate::studio_ui::theme;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum AssetKind {
    #[default]
    All,
    Model,
    Sound,
    Image,
}

impl AssetKind {
    fn of(p: &Path) -> Option<AssetKind> {
        let e = p.extension()?.to_string_lossy().to_ascii_lowercase();
        Some(match e.as_str() {
            "rbxm" | "rbxmx" | "glb" | "gltf" | "obj" | "fbx" | "stl" | "ply" | "mesh" => AssetKind::Model,
            "ogg" | "mp3" | "wav" | "flac" | "m4a" => AssetKind::Sound,
            "png" | "jpg" | "jpeg" | "bmp" | "tga" | "webp" => AssetKind::Image,
            _ => return None,
        })
    }
    fn label(self) -> &'static str {
        match self {
            AssetKind::All => "All",
            AssetKind::Model => "Models",
            AssetKind::Sound => "Sounds",
            AssetKind::Image => "Images",
        }
    }
}

pub fn assets_dir() -> PathBuf {
    rustudio_core::paths::data().join("Assets")
}

fn scan(kind: AssetKind, query: &str) -> Vec<(PathBuf, AssetKind, u64)> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<(PathBuf, AssetKind, u64)>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                if depth > 0 {
                    walk(&p, depth - 1, out);
                }
            } else if let Some(k) = AssetKind::of(&p) {
                out.push((p, k, m.len()));
            }
        }
    }
    let dir = assets_dir();
    for sub in ["Models", "Sounds", "Images"] {
        let _ = std::fs::create_dir_all(dir.join(sub));
    }
    let mut out = Vec::new();
    walk(&dir, 4, &mut out);
    let q = query.trim().to_lowercase();
    out.retain(|(p, k, _)| (kind == AssetKind::All || *k == kind) && (q.is_empty() || p.to_string_lossy().to_lowercase().contains(&q)));
    out.sort_by(|a, b| a.0.file_name().cmp(&b.0.file_name()));
    out
}

fn size_text(n: u64) -> String {
    match n {
        0..=1023 => format!("{n} B"),
        1024..=1_048_575 => format!("{:.0} KB", n as f64 / 1024.0),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.0),
    }
}

impl Editor {
    pub(crate) fn toolbox_my_assets(&mut self, ui: &mut egui::Ui) {
        let t = theme::current();
        ui.horizontal(|ui| {
            for k in [AssetKind::All, AssetKind::Model, AssetKind::Sound, AssetKind::Image] {
                let on = self.toolbox.my_kind == k;
                let b = egui::Button::new(RichText::new(k.label()).color(if on { t.text_on_accent } else { t.text }))
                    .fill(if on { t.accent } else { t.pill_bg })
                    .corner_radius(CornerRadius::same(12));
                if ui.add(b).clicked() {
                    self.toolbox.my_kind = k;
                }
            }
        });
        ui.add(egui::TextEdit::singleline(&mut self.toolbox.my_query).hint_text("Search my assets").desired_width(f32::INFINITY));
        ui.add_space(4.0);
        let list = scan(self.toolbox.my_kind, &self.toolbox.my_query);
        if list.is_empty() {
            ui.add_space(10.0);
            ui.label(RichText::new("No assets yet").strong());
            ui.label(
                RichText::new(
                    "Put models (.rbxm, .fbx, .obj, .glb), sounds (.ogg, .mp3, .wav) and images (.png, .jpg) in Files › iosStudios › Assets. Claude can save them there for you too.",
                )
                .color(t.text_muted),
            );
            return;
        }
        let mut act: Option<(PathBuf, AssetKind)> = None;
        egui::ScrollArea::vertical().id_salt("my_assets").auto_shrink([false, false]).show(ui, |ui| {
            for (p, k, size) in &list {
                egui::Frame::new().fill(t.card).stroke(Stroke::new(1.0, t.border_subtle)).corner_radius(CornerRadius::same(10)).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let tag = match k {
                            AssetKind::Model => "3D",
                            AssetKind::Sound => "♪",
                            AssetKind::Image => "IMG",
                            AssetKind::All => "",
                        };
                        let (r, _) = ui.allocate_exact_size(Vec2::new(34.0, 30.0), egui::Sense::hover());
                        ui.painter().rect_filled(r, 7.0, t.accent_soft);
                        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, tag, egui::FontId::proportional(11.0), t.text);
                        ui.vertical(|ui| {
                            let rel = p.strip_prefix(assets_dir()).unwrap_or(p);
                            ui.label(RichText::new(p.file_name().unwrap_or_default().to_string_lossy()).color(t.text));
                            ui.label(RichText::new(format!("{} · {}", rel.parent().map(|x| x.display().to_string()).unwrap_or_default(), size_text(*size))).small().color(t.text_dim));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let b = egui::Button::new(RichText::new("Insert").color(t.text_on_accent)).fill(t.accent).corner_radius(CornerRadius::same(10)).min_size(Vec2::new(64.0, 30.0));
                            if ui.add(b).clicked() {
                                act = Some((p.clone(), *k));
                            }
                        });
                    });
                });
                ui.add_space(4.0);
            }
        });
        if let Some((p, k)) = act {
            self.insert_my_asset(&p, k);
        }
    }

    fn insert_my_asset(&mut self, p: &Path, k: AssetKind) {
        let url = format!("file://{}", p.display());
        let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        match k {
            AssetKind::Model | AssetKind::All => self.insert_model_file(p.to_path_buf()),
            AssetKind::Sound => {
                let parent = self.game.doc.default_parent();
                self.insert_with_props(parent, "Sound", &name, json!({ "SoundId": url, "Volume": 0.5 }));
            }
            AssetKind::Image => {
                // Onto the selected part's front, or a new board part.
                let sel = self.game.doc.selection.first().copied().filter(|r| {
                    self.game.doc.dom.get_by_ref(*r).is_some_and(|i| rustudio_core::doc::is_a(i.class.as_str(), "BasePart"))
                });
                let target = match sel {
                    Some(r) => r,
                    None => {
                        let parent = self.game.doc.default_parent();
                        match self.insert_with_props(parent, "Part", &name, json!({ "Size": [8, 8, 0.4], "Anchored": true, "Position": [0, 4, 0] })) {
                            Some(r) => r,
                            None => return,
                        }
                    }
                };
                self.insert_with_props(target, "Decal", &name, json!({ "Texture": url, "Face": "Front" }));
            }
        }
    }

    fn insert_with_props(&mut self, parent: rbx_dom_weak::types::Ref, class: &str, name: &str, props: serde_json::Value) -> Option<rbx_dom_weak::types::Ref> {
        let map = props.as_object().cloned().unwrap_or_default();
        let (props, _) = match Self::mcp_resolve_props(class, &map) {
            Ok(v) => v,
            Err(e) => {
                self.error(format!("Couldn't insert {name}: {e}"));
                return None;
            }
        };
        let mut b = InstanceBuilder::new(class).with_name(name);
        for (k, v) in props {
            b.add_property(ustr(&k), v);
        }
        let r = self.game.doc.insert(parent, b);
        self.game.doc.selection = vec![r];
        self.info(format!("Inserted {name}"));
        Some(r)
    }
}
