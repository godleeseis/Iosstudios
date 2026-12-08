//! Project hub ("My Games" on Home): every place file in the app's folder
//! as a card with a thumbnail, when it was last edited and how many saved
//! versions it has; tap to open, and a menu to restore a version, duplicate
//! or move it to the Trash folder. Thumbnails are taken from the 3D view
//! each time a place is saved (`capture_thumbnail`). An iosStudios 2.0
//! feature.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use egui::{CornerRadius, Pos2, Rect, RichText, Sense, Stroke, Vec2};

use super::Do;
use crate::app::Editor;
use crate::studio_ui::theme;

/// Folders in the app's folder that aren't the person's games.
const SKIP_DIRS: &[&str] = &["Versions", "Trash", "Library", "rustudio", "Plugins", "Logs", "classic-sounds", "content", "studio", "Studio", "PlatformContent", "ExtraContent", "cache", "Cache"];
const RESCAN: Duration = Duration::from_secs(4);
const THUMB_W: u32 = 480;

#[derive(Clone)]
pub struct Game {
    pub path: PathBuf,
    pub name: String,
    pub modified: SystemTime,
    pub size: u64,
}

thread_local! {
    static SCAN: RefCell<Option<(Instant, Vec<Game>)>> = const { RefCell::new(None) };
    static TEX: RefCell<HashMap<PathBuf, (SystemTime, egui::TextureHandle)>> = RefCell::new(HashMap::new());
}

fn data_root() -> PathBuf {
    rustudio_core::paths::data()
}

pub fn thumb_path(place: &Path) -> PathBuf {
    data_root().join(".iosstudios").join("thumbs").join(format!("{}.png", rustudio_core::versions::path_key(place)))
}

fn scan() -> Vec<Game> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<Game>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                if depth > 0 && !SKIP_DIRS.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
                    walk(&p, depth - 1, out);
                }
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("rbxl") || x.eq_ignore_ascii_case("rbxlx")) {
                out.push(Game {
                    name: p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(name),
                    path: p,
                    modified: m.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    size: m.len(),
                });
            }
        }
    }
    let mut out = Vec::new();
    walk(&data_root(), 3, &mut out);
    out.sort_by(|a, b| b.modified.cmp(&a.modified));
    out
}

pub fn games() -> Vec<Game> {
    SCAN.with(|s| {
        let mut s = s.borrow_mut();
        if s.as_ref().is_none_or(|(at, _)| at.elapsed() > RESCAN) {
            *s = Some((Instant::now(), scan()));
        }
        s.as_ref().unwrap().1.clone()
    })
}

fn rescan_soon() {
    SCAN.with(|s| *s.borrow_mut() = None);
}

fn ago(t: SystemTime) -> String {
    let s = t.elapsed().map(|d| d.as_secs()).unwrap_or(0);
    match s {
        0..=59 => "just now".into(),
        60..=3599 => format!("{}m ago", s / 60),
        3600..=86_399 => format!("{}h ago", s / 3600),
        _ => format!("{}d ago", s / 86_400),
    }
}

fn texture(ctx: &egui::Context, place: &Path) -> Option<egui::TextureHandle> {
    let tp = thumb_path(place);
    let mtime = std::fs::metadata(&tp).and_then(|m| m.modified()).ok()?;
    if let Some(t) = TEX.with(|c| c.borrow().get(&tp).filter(|(m, _)| *m == mtime).map(|(_, t)| t.clone())) {
        return Some(t);
    }
    let img = image::open(&tp).ok()?.to_rgba8();
    let ci = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
    let t = ctx.load_texture(format!("game-thumb:{}", tp.display()), ci, egui::TextureOptions::LINEAR);
    TEX.with(|c| c.borrow_mut().insert(tp, (mtime, t.clone())));
    Some(t)
}

fn unique(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut p = dir.join(format!("{stem}.{ext}"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{stem} {n}.{ext}"));
        n += 1;
    }
    p
}

impl Editor {
    /// After saving a place: its thumbnail from the 3D view as it is now.
    pub(crate) fn capture_thumbnail(&mut self, place: &Path) {
        let Some((w, h, rgba)) = self.game.renderer.as_ref().zip(self.game.render_state.as_ref()).and_then(|(r, rs)| r.read_frame(rs)) else {
            return;
        };
        let Some(mut img) = image::RgbaImage::from_raw(w, h, rgba) else { return };
        for px in img.pixels_mut() {
            px.0[3] = 255;
        }
        // A 16:9 crop from the middle, like a game card.
        let (cw, ch) = if w * 9 > h * 16 { (h * 16 / 9, h) } else { (w, w * 9 / 16) };
        let img = image::imageops::crop_imm(&img, (w - cw) / 2, (h - ch) / 2, cw, ch).to_image();
        let img = image::imageops::resize(&img, THUMB_W, THUMB_W * 9 / 16, image::imageops::FilterType::Triangle);
        let tp = thumb_path(place);
        if let Some(d) = tp.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = img.save(&tp);
        rescan_soon();
    }

    pub(super) fn start_games_section(&mut self, ui: &mut egui::Ui, searching: bool, todo: &mut Vec<Do>) {
        let list: Vec<Game> = games().into_iter().filter(|g| self.matches(&g.name)).collect();
        if searching && list.is_empty() {
            return;
        }
        if !self.fold_header(ui, "games", "My Games", Some(list.len().to_string()), todo) {
            return;
        }
        let pal = theme::current();
        if list.is_empty() {
            ui.label(
                RichText::new("Places you save in this app show up here, with a picture of the last thing you were looking at.")
                    .color(pal.text_muted),
            );
            ui.add_space(8.0);
            return;
        }
        let avail = ui.available_width().min(1100.0);
        let gap = 12.0;
        let cols = ((avail + gap) / (170.0 + gap)).floor().clamp(1.0, 5.0);
        let card_w = ((avail - gap * (cols - 1.0)) / cols).floor();
        let thumb_h = (card_w * 9.0 / 16.0).round();
        let card_h = thumb_h + 58.0;
        let ctx = ui.ctx().clone();
        for row in list.chunks(cols as usize) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for g in row {
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click());
                    let hover = resp.hovered();
                    let p = ui.painter();
                    p.rect_filled(r, CornerRadius::same(14), if hover { pal.start_card_hover } else { pal.start_card });
                    p.rect_stroke(r, CornerRadius::same(14), Stroke::new(1.0, if hover { pal.accent } else { pal.border }), egui::StrokeKind::Inside);
                    let tr = Rect::from_min_size(r.min, Vec2::new(card_w, thumb_h));
                    let round = CornerRadius { nw: 14, ne: 14, sw: 0, se: 0 };
                    match texture(&ctx, &g.path) {
                        Some(tex) => {
                            egui::Image::new(&tex).corner_radius(round).paint_at(ui, tr);
                        }
                        None => {
                            p.rect_filled(tr, round, pal.panel_alt);
                            // A cube mark, like the app icon.
                            let c = tr.center();
                            let s = thumb_h * 0.18;
                            let pts = [Pos2::new(c.x, c.y - s), Pos2::new(c.x + s * 0.87, c.y - s * 0.5), Pos2::new(c.x + s * 0.87, c.y + s * 0.5), Pos2::new(c.x, c.y + s), Pos2::new(c.x - s * 0.87, c.y + s * 0.5), Pos2::new(c.x - s * 0.87, c.y - s * 0.5)];
                            p.add(egui::Shape::closed_line(pts.to_vec(), Stroke::new(2.0, pal.accent)));
                        }
                    }
                    let name_font = egui::FontId::proportional(14.0);
                    p.text(Pos2::new(r.min.x + 12.0, tr.max.y + 18.0), egui::Align2::LEFT_CENTER, super::elide(p, &g.name, &name_font, card_w - 44.0), name_font, pal.text);
                    let versions = rustudio_core::versions::list(&g.path).len();
                    let sub = if versions > 0 { format!("{} · {} versions", ago(g.modified), versions) } else { ago(g.modified) };
                    p.text(Pos2::new(r.min.x + 12.0, tr.max.y + 39.0), egui::Align2::LEFT_CENTER, sub, egui::FontId::proportional(11.5), pal.text_muted);
                    if hover {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    // The ⋯ menu (also on long-press / right-click).
                    let mr = Rect::from_center_size(Pos2::new(r.max.x - 18.0, tr.max.y + 18.0), Vec2::splat(28.0));
                    let menu = ui.interact(mr, egui::Id::new(("game-menu", &g.path)), Sense::click());
                    ui.painter().text(mr.center(), egui::Align2::CENTER_CENTER, "⋯", egui::FontId::proportional(18.0), if menu.hovered() { pal.text } else { pal.text_muted });
                    let popup_id = egui::Id::new(("game-popup", &g.path));
                    if menu.clicked() {
                        egui::Popup::toggle_id(ui.ctx(), popup_id);
                    } else if resp.clicked() {
                        todo.push(Do::OpenFile(Some(g.path.clone())));
                    }
                    egui::Popup::menu(&menu).id(popup_id).show(|ui| self.game_menu(ui, g, todo));
                    resp.context_menu(|ui| self.game_menu(ui, g, todo));
                }
            });
            ui.add_space(gap);
        }
    }

    fn game_menu(&mut self, ui: &mut egui::Ui, g: &Game, todo: &mut Vec<Do>) {
        ui.set_min_width(200.0);
        if ui.button("Open").clicked() {
            todo.push(Do::OpenFile(Some(g.path.clone())));
            ui.close();
        }
        let versions = rustudio_core::versions::list(&g.path);
        ui.menu_button(format!("Versions ({})", versions.len()), |ui| {
            if versions.is_empty() {
                ui.label("Earlier versions appear here after you save again.");
            }
            for (v, when, _) in versions.iter().take(20) {
                let label = chrono::DateTime::<chrono::Local>::from(*when).format("%b %-d, %-I:%M %p").to_string();
                if ui.button(format!("Restore {label}")).on_hover_text(v.display().to_string()).clicked() {
                    match rustudio_core::versions::restore(&g.path, v) {
                        Ok(()) => {
                            self.info(format!("Restored {} to the version from {label}", g.name));
                            rescan_soon();
                            todo.push(Do::OpenFile(Some(g.path.clone())));
                        }
                        Err(e) => self.error(format!("Couldn't restore: {e}")),
                    }
                    ui.close();
                }
            }
        });
        if ui.button("Duplicate").clicked() {
            let dir = g.path.parent().map(Path::to_path_buf).unwrap_or_else(data_root);
            let ext = g.path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| "rbxl".into());
            let dest = unique(&dir, &format!("{} copy", g.name), &ext);
            match std::fs::copy(&g.path, &dest) {
                Ok(_) => {
                    let _ = std::fs::copy(thumb_path(&g.path), thumb_path(&dest));
                    self.info(format!("Duplicated as {}", dest.file_name().unwrap_or_default().to_string_lossy()));
                }
                Err(e) => self.error(format!("Couldn't duplicate: {e}")),
            }
            rescan_soon();
            ui.close();
        }
        if ui.button(RichText::new("Move to Trash").color(theme::current().danger)).clicked() {
            let trash = data_root().join("Trash");
            let _ = std::fs::create_dir_all(&trash);
            let ext = g.path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| "rbxl".into());
            let dest = unique(&trash, &g.name, &ext);
            match std::fs::rename(&g.path, &dest) {
                Ok(()) => self.info(format!("Moved {} to the Trash folder (Files > iosStudios > Trash)", g.name)),
                Err(e) => self.error(format!("Couldn't move it: {e}")),
            }
            rescan_soon();
            ui.close();
        }
    }
}
