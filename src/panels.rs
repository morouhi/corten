//! The side bar: files, search and source control.

use crate::app::{badge, icon_button, mark_color, App};
use crate::commands::Cmd;
use crate::editor::editor_id;
use crate::overlays::{toggle, Modal};
use crate::search::{self, FileHits, Query};
use crate::theme::{self, icon, Theme};
use crate::lang;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Key, Rect, RichText, Sense, Stroke, StrokeKind, Ui};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;

const ROW: f32 = 22.0;

#[derive(Default)]
pub struct Explorer {
    pub expanded: BTreeSet<PathBuf>,
    /// Folder contents: path and whether it is a folder.
    dirs: BTreeMap<PathBuf, Vec<(PathBuf, bool)>>,
    pub selected: Option<PathBuf>,
    editing: Option<Editing>,
    /// Read the folders again on the next frame.
    pub stale: bool,
    scroll_to: bool,
}

struct Editing {
    /// The item being renamed, or `None` for a new one.
    target: Option<PathBuf>,
    parent: PathBuf,
    folder: bool,
    text: String,
    started: bool,
}

struct Row {
    path: PathBuf,
    dir: bool,
    depth: usize,
    /// The line where a new name is typed.
    new: bool,
}

fn read_dir(p: &Path) -> Vec<(PathBuf, bool)> {
    let mut v: Vec<(PathBuf, bool)> = std::fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| { let n = e.file_name(); n != ".git" && n != ".DS_Store" })
        .map(|e| (e.path(), e.path().is_dir()))
        .collect();
    let key = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| natural(&key(&a.0), &key(&b.0))));
    v
}

/// Orders file2 before file10.
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    let num = |it: &mut std::iter::Peekable<std::str::Chars>| {
        let mut n = 0u64;
        while let Some(d) = it.peek().and_then(|c| c.to_digit(10)) { n = n.saturating_mul(10).saturating_add(d as u64); it.next(); }
        n
    };
    loop {
        let o = match (a.peek(), b.peek()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => num(&mut a).cmp(&num(&mut b)),
            _ => a.next().cmp(&b.next()),
        };
        if o.is_ne() { return o; }
    }
}

impl Explorer {
    /// Opens the folders above a file and selects it.
    pub fn reveal(&mut self, p: &Path, root: Option<&Path>) {
        let Some(root) = root.filter(|r| p.starts_with(r)) else { return };
        if self.selected.as_deref() == Some(p) { return; }
        for d in p.ancestors().skip(1).take_while(|d| d.starts_with(root)) { self.expanded.insert(d.to_path_buf()); }
        self.selected = Some(p.to_path_buf());
        self.scroll_to = true;
    }

    fn rows(&mut self, root: &Path) -> Vec<Row> {
        if std::mem::take(&mut self.stale) { self.dirs.clear(); }
        let mut out = vec![];
        self.add(root, 0, &mut out);
        out
    }
    fn add(&mut self, dir: &Path, depth: usize, out: &mut Vec<Row>) {
        if let Some(e) = self.editing.as_ref().filter(|e| e.target.is_none() && e.parent == dir) {
            out.push(Row { path: dir.to_path_buf(), dir: e.folder, depth, new: true });
        }
        let list = self.dirs.entry(dir.to_path_buf()).or_insert_with(|| read_dir(dir)).clone();
        for (p, is_dir) in list {
            let open = is_dir && self.expanded.contains(&p) && depth < 60;
            out.push(Row { path: p.clone(), dir: is_dir, depth, new: false });
            if open { self.add(&p, depth + 1, out); }
        }
    }
}

fn header(ui: &mut Ui, t: &Theme, text: &str) -> Rect {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 35.0), Sense::hover());
    ui.painter().with_clip_rect(r).text(pos2(r.left() + 20.0, r.center().y), Align2::LEFT_CENTER, text, FontId::proportional(11.0), t.dim);
    r
}

fn big_button(ui: &mut Ui, t: &Theme, text: &str, on: bool) -> bool {
    let b = egui::Button::new(RichText::new(text).color(t.on_accent)).fill(t.accent).stroke(Stroke::NONE).corner_radius(3.0).min_size(vec2(ui.available_width(), 27.0));
    ui.with_layout(egui::Layout::top_down_justified(egui::Align::Center), |ui| ui.add_enabled(on, b).clicked()).inner
}

/// Paints the end of a long name as an ellipsis.
fn fit(ui: &Ui, text: &str, font: FontId, c: Color32, w: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.into(), font, c);
    job.wrap = egui::text::TextWrapping::truncate_at_width(w.max(10.0));
    ui.painter().layout_job(job)
}

impl App {
    pub fn explorer_view(&mut self, ui: &mut Ui) {
        let t = self.theme.clone();
        ui.spacing_mut().item_spacing.y = 0.0;
        let h = header(ui, &t, "EXPLORER");
        let Some(root) = self.folder.clone() else {
            egui::Frame::NONE.inner_margin(egui::Margin::symmetric(20, 6)).show(ui, |ui| {
                ui.add(egui::Label::new("You have not yet opened a folder.").wrap());
                ui.add_space(10.0);
                if big_button(ui, &t, "Open Folder", true) { self.run(Cmd::OpenFolder); }
            });
            return;
        };
        let over = ui.rect_contains_pointer(ui.max_rect().union(h));
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
        let name = root.file_name().unwrap_or(root.as_os_str()).to_string_lossy().to_uppercase();
        let g = { let mut j = egui::text::LayoutJob::simple_singleline(name, theme::bold(11.0), t.text); j.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - 130.0); ui.painter().layout_job(j) };
        ui.painter().galley(pos2(r.left() + 20.0, r.center().y - g.size().y / 2.0), g, t.text);
        let mut act: Option<(bool, bool)> = None;
        if over {
            let mut x = r.right() - 18.0;
            for (n, ic, tip) in [(3, icon::COLLAPSE, "Collapse Folders"), (2, icon::REFRESH, "Refresh"), (1, icon::FOLDER_PLUS, "New Folder..."), (0, icon::FILE_PLUS, "New File...")] {
                if icon_button(ui, Rect::from_center_size(pos2(x, r.center().y), vec2(22.0, 20.0)), ic, tip, 14.0, t.dim, &t).clicked() {
                    match n {
                        3 => { self.explorer.expanded.clear(); self.explorer.expanded.insert(root.clone()); }
                        2 => { self.explorer.stale = true; self.refresh_git(); }
                        n => act = Some((n == 1, true)),
                    }
                }
                x -= 23.0;
            }
        }
        if let Some((folder, _)) = act {
            // Next to the selected item, or inside it if it is a folder.
            let parent = match &self.explorer.selected { Some(s) if s.is_dir() => s.clone(), Some(s) if s.starts_with(&root) => s.parent().unwrap_or(&root).to_path_buf(), _ => root.clone() };
            self.new_item(parent, folder);
        }

        let rows = self.explorer.rows(&root);
        let editor_focus = ui.memory(|m| m.has_focus(editor_id()));
        let mut clicked: Option<(PathBuf, bool, bool)> = None;
        let mut menu: Option<(PathBuf, u8)> = None;
        let mut finish: Option<bool> = None;
        let target = std::mem::take(&mut self.explorer.scroll_to).then(|| rows.iter().position(|r| !r.new && Some(&r.path) == self.explorer.selected.as_ref())).flatten();
        let area = egui::ScrollArea::vertical().auto_shrink([false, false]);
        area.show_viewport(ui, |ui, view| {
            let w = ui.available_width();
            let top = ui.max_rect().top();
            let left = ui.max_rect().left();
            ui.set_height(rows.len() as f32 * ROW + 40.0);
            if let Some(i) = target {
                let y = i as f32 * ROW;
                if y < view.top() || y + ROW > view.bottom() { ui.scroll_to_rect(Rect::from_min_size(pos2(left, top + y), vec2(w, ROW)), Some(egui::Align::Center)); }
            }
            let first = (view.top() / ROW).max(0.0) as usize;
            let last = ((view.bottom() / ROW) as usize + 1).min(rows.len());
            for (i, row) in rows.iter().enumerate().take(last).skip(first.min(last)) {
                let r = Rect::from_min_size(pos2(left, top + i as f32 * ROW), vec2(w, ROW));
                let x = r.left() + 16.0 + row.depth as f32 * 10.0;
                let renaming = !row.new && self.explorer.editing.as_ref().is_some_and(|e| e.target.as_ref() == Some(&row.path));
                let resp = ui.interact(r, ui.scope_id().with(("row", &row.path, row.new)), Sense::click());
                let sel = !row.new && self.explorer.selected.as_ref() == Some(&row.path);
                if sel { ui.painter().rect_filled(r, 0.0, t.selected); } else if resp.hovered() || resp.context_menu_opened() { ui.painter().rect_filled(r, 0.0, t.hover); }
                if sel && !editor_focus && resp.has_focus() { ui.painter().rect_stroke(r, 0.0, Stroke::new(1.0, t.accent), StrokeKind::Inside); }
                for d in 0..row.depth { ui.painter().vline(r.left() + 20.5 + d as f32 * 10.0, r.y_range(), Stroke::new(1.0, t.guide.gamma_multiply(0.8))); }
                let cy = r.center().y;
                if row.dir {
                    let open = self.explorer.expanded.contains(&row.path) && !row.new;
                    ui.painter().text(pos2(x, cy), Align2::CENTER_CENTER, if open { icon::DOWN } else { icon::RIGHT }, theme::icon_font(14.0), t.dim);
                } else if !row.new {
                    badge(ui, pos2(x + 1.0, cy), lang::of(Some(&row.path)), &t);
                }
                let tx = x + 14.0;
                if row.new || renaming {
                    let e = self.explorer.editing.as_mut().expect("checked above");
                    let id = egui::Id::unique("explorer-name");
                    let out = egui::TextEdit::singleline(&mut e.text).id(id).margin(vec2(3.0, 2.0)).desired_width(r.right() - tx - 12.0);
                    let er = ui.put(Rect::from_min_max(pos2(tx - 3.0, r.top()), pos2(r.right() - 6.0, r.bottom())), out);
                    if !e.started {
                        e.started = true;
                        er.request_focus();
                        // Select the name without its extension.
                        let n = e.text.rfind('.').filter(|n| *n > 0 && !e.folder).map_or(e.text.chars().count(), |b| e.text[..b].chars().count());
                        let mut st = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
                        st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(n))));
                        st.store(ui.ctx(), id);
                    } else if er.lost_focus() {
                        finish = Some(!ui.input(|i| i.key_pressed(Key::Escape)));
                        // The editor gets the keyboard next and must not see this Enter.
                        ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));
                    }
                    continue;
                }
                let mark = self.git.as_ref().and_then(|g| g.marks.get(&row.path)).copied();
                let c = mark.map_or(t.text, |m| mark_color(m, &t));
                let g = fit(ui, &row.path.file_name().unwrap_or_default().to_string_lossy(), FontId::proportional(13.0), c, r.right() - tx - 26.0);
                ui.painter().galley(pos2(tx, cy - g.size().y / 2.0), g, c);
                if let Some(m) = mark {
                    let at = pos2(r.right() - 14.0, cy);
                    if row.dir { ui.painter().circle_filled(at, 3.0, c.gamma_multiply(0.7)); } else { ui.painter().text(at, Align2::CENTER_CENTER, m, FontId::proportional(11.5), c); }
                }
                if resp.clicked() || resp.double_clicked() {
                    clicked = Some((row.path.clone(), row.dir, resp.double_clicked()));
                }
                resp.context_menu(|ui| {
                    ui.set_min_width(190.0);
                    let mut item = |ui: &mut Ui, s: &str, n: u8| if ui.button(s).clicked() { menu = Some((row.path.clone(), n)); };
                    item(ui, "New File...", 0);
                    item(ui, "New Folder...", 1);
                    ui.separator();
                    item(ui, "Rename...", 2);
                    item(ui, "Delete", 3);
                    ui.separator();
                    item(ui, "Copy Path", 4);
                    item(ui, "Copy Relative Path", 5);
                    item(ui, if cfg!(target_os = "macos") { "Reveal in Finder" } else { "Open Containing Folder" }, 6);
                });
            }
        });
        if let Some((p, dir, twice)) = clicked {
            self.explorer.selected = Some(p.clone());
            if dir {
                if !twice && !self.explorer.expanded.remove(&p) { self.explorer.expanded.insert(p); }
            } else {
                self.open_file(&p, !twice);
            }
        }
        if let Some((p, n)) = menu {
            let dir = if p.is_dir() { p.clone() } else { p.parent().unwrap_or(&root).to_path_buf() };
            match n {
                0 | 1 => self.new_item(dir, n == 1),
                2 => self.explorer.editing = Some(Editing { parent: p.parent().unwrap_or(&root).to_path_buf(), folder: p.is_dir(), text: p.file_name().unwrap_or_default().to_string_lossy().into_owned(), target: Some(p), started: false }),
                3 => self.modal = Some(Modal::Delete(p)),
                4 => self.ctx.copy_text(p.to_string_lossy().into_owned()),
                5 => self.ctx.copy_text(self.short(&p)),
                _ => reveal(&p),
            }
        }
        if let Some(ok) = finish { self.finish_editing(ok); }
    }

    fn new_item(&mut self, parent: PathBuf, folder: bool) {
        self.explorer.expanded.insert(parent.clone());
        self.explorer.editing = Some(Editing { target: None, parent, folder, text: String::new(), started: false });
    }

    fn finish_editing(&mut self, ok: bool) {
        let Some(e) = self.explorer.editing.take() else { return };
        let name = e.text.trim();
        if !ok || name.is_empty() { return; }
        let to = e.parent.join(name);
        if e.target.as_ref() == Some(&to) { return; }
        // On case-insensitive disks a rename may only change capitals.
        let same = e.target.as_ref().is_some_and(|f| f.canonicalize().ok().zip(to.canonicalize().ok()).is_some_and(|(a, b)| a == b));
        if to.symlink_metadata().is_ok() && !same {
            return self.toast_error(format!("\"{name}\" already exists here."));
        }
        let r = match &e.target {
            Some(from) => std::fs::rename(from, &to),
            None if e.folder => std::fs::create_dir_all(&to),
            None => to.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::File::create_new(&to).map(|_| ())),
        };
        if let Err(err) = r { return self.toast_error(format!("{name}: {err}")); }
        self.explorer.stale = true;
        match e.target {
            Some(from) => {
                if self.explorer.expanded.remove(&from) { self.explorer.expanded.insert(to.clone()); }
                self.moved(&from, &to);
                self.explorer.selected = Some(to);
            }
            None if e.folder => { self.explorer.expanded.insert(to.clone()); self.explorer.selected = Some(to); }
            None => { self.open_file(&to, false); self.refresh_files(); self.refresh_git(); }
        }
    }

    pub fn delete(&mut self, p: &Path) {
        if let Err(e) = trash::delete(p) { return self.toast_error(format!("Could not move to the trash: {e}")); }
        let ids: Vec<u64> = self.docs.iter().filter(|d| d.path.as_ref().is_some_and(|q| q.starts_with(p)) && !d.buf.is_dirty()).map(|d| d.id).collect();
        for id in ids { self.close_now(id); }
        self.explorer.stale = true;
        self.explorer.selected = None;
        self.refresh_files();
        self.refresh_git();
    }

    // ---- search ----------------------------------------------------------------------

    pub fn search_view(&mut self, ui: &mut Ui) {
        let t = self.theme.clone();
        header(ui, &t, "SEARCH");
        let Some(root) = self.folder.clone() else {
            egui::Frame::NONE.inner_margin(egui::Margin::symmetric(20, 6)).show(ui, |ui| {
                ui.add(egui::Label::new("Open a folder to search in its files.").wrap());
                ui.add_space(10.0);
                if big_button(ui, &t, "Open Folder", true) { self.run(Cmd::OpenFolder); }
            });
            return;
        };
        let s = &mut self.search;
        let now = ui.input(|i| i.time);
        egui::Frame::NONE.inner_margin(egui::Margin { left: 16, right: 12, top: 0, bottom: 6 }).show(ui, |ui| {
            let before = s.query.clone();
            let r = search_input(ui, &t, "project-search", &mut s.query, "Search");
            if std::mem::take(&mut s.focus) {
                r.request_focus();
                let n = s.query.text.chars().count();
                let mut st = egui::TextEdit::load_state(ui.ctx(), r.id).unwrap_or_default();
                st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(n))));
                st.store(ui.ctx(), r.id);
            }
            if s.query != before { s.due = Some(now + 0.25); }
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) { s.due = Some(now); }
        });
        if let Some(d) = s.due {
            if now >= d { s.due = None; s.start(root.clone(), ui.ctx().clone()); } else { ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(d - now)); }
        }
        s.receive();
        let total: usize = s.results.iter().map(|f| f.hits.len()).sum();
        let note = match (&s.error, s.query.text.is_empty(), total) {
            (Some(e), ..) => (e.clone(), t.error),
            (_, true, _) => (String::new(), t.dim),
            (_, _, 0) if s.rx.is_some() || s.due.is_some() => ("Searching...".into(), t.dim),
            (_, _, 0) => ("No results found.".into(), t.dim),
            (_, _, n) => {
                let plus = if n >= search::MAX_HITS { "+" } else { "" };
                (format!("{n}{plus} result{} in {} file{}", if n == 1 { "" } else { "s" }, s.results.len(), if s.results.len() == 1 { "" } else { "s" }), t.dim)
            }
        };
        if !note.0.is_empty() {
            egui::Frame::NONE.inner_margin(egui::Margin { left: 20, right: 12, top: 0, bottom: 6 }).show(ui, |ui| ui.add(egui::Label::new(RichText::new(note.0).size(12.0).color(note.1)).wrap()));
        }
        // One flat list of rows, so that only visible ones are drawn.
        let mut rows: Vec<(usize, Option<usize>)> = vec![];
        for (i, f) in self.search.results.iter().enumerate() {
            rows.push((i, None));
            if !self.search.closed.contains(&f.path) { rows.extend((0..f.hits.len()).map(|h| (i, Some(h)))); }
        }
        let mut open = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, ROW, rows.len(), |ui, range| {
            for (fi, hi) in &rows[range] {
                let f = &self.search.results[*fi];
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                if resp.hovered() { ui.painter().rect_filled(r, 0.0, t.hover); }
                let cy = r.center().y;
                match hi {
                    None => {
                        let shut = self.search.closed.contains(&f.path);
                        ui.painter().text(pos2(r.left() + 14.0, cy), Align2::CENTER_CENTER, if shut { icon::RIGHT } else { icon::DOWN }, theme::icon_font(14.0), t.dim);
                        badge(ui, pos2(r.left() + 31.0, cy), lang::of(Some(&f.path)), &t);
                        let name = f.path.file_name().unwrap_or_default().to_string_lossy();
                        let g = fit(ui, &name, FontId::proportional(13.0), t.text, r.width() - 84.0);
                        let x = r.left() + 44.0 + g.size().x + 8.0;
                        ui.painter().galley(pos2(r.left() + 44.0, cy - g.size().y / 2.0), g, t.text);
                        let rel = f.path.strip_prefix(&root).unwrap_or(&f.path).parent().unwrap_or(Path::new("")).to_string_lossy().into_owned();
                        if r.right() - 44.0 - x > 24.0 {
                            let g = fit(ui, &rel, FontId::proportional(11.5), t.faint, r.right() - 44.0 - x);
                            ui.painter().galley(pos2(x, cy - g.size().y / 2.0 + 0.5), g, t.faint);
                        }
                        let n = ui.painter().layout_no_wrap(f.hits.len().to_string(), FontId::proportional(10.5), t.text);
                        let b = Rect::from_center_size(pos2(r.right() - 22.0, cy), vec2((n.size().x + 10.0).max(18.0), 16.0));
                        ui.painter().rect_filled(b, 8.0, t.selected);
                        ui.painter().galley(b.center() - n.size() / 2.0, n, t.text);
                        if resp.clicked() { open = Some((*fi, None)); }
                    }
                    Some(h) => {
                        let hit = &f.hits[*h];
                        let font = FontId::proportional(12.5);
                        let fmt = |c, bg| egui::text::TextFormat { font_id: font.clone(), color: c, background: bg, ..Default::default() };
                        let mut job = egui::text::LayoutJob::default();
                        let none = Color32::TRANSPARENT;
                        job.append(&hit.text[..hit.mark.0], 0.0, fmt(t.dim, none));
                        job.append(&hit.text[hit.mark.0..hit.mark.1], 0.0, fmt(t.text, t.find));
                        job.append(&hit.text[hit.mark.1..], 0.0, fmt(t.dim, none));
                        job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - 56.0);
                        let g = ui.painter().layout_job(job);
                        ui.painter().galley(pos2(r.left() + 44.0, cy - g.size().y / 2.0), g, t.dim);
                        if resp.clicked() { open = Some((*fi, Some((*h, resp.double_clicked())))); }
                        resp.on_hover_text(format!("Line {}", hit.line + 1));
                    }
                }
            }
        });
        if let Some((fi, h)) = open {
            let p = self.search.results[fi].path.clone();
            match h {
                None => if !self.search.closed.remove(&p) { self.search.closed.insert(p); },
                Some((h, twice)) => {
                    let hit = self.search.results[fi].hits[h].clone();
                    if self.open_file(&p, !twice) {
                        if let Some(d) = self.doc() {
                            let (a, b) = (d.buf.pos_at(hit.line, hit.start), d.buf.pos_at(hit.line, hit.end));
                            d.select(a..b);
                        }
                    }
                }
            }
        }
    }

    // ---- source control ----------------------------------------------------------------

    pub fn git_view(&mut self, ui: &mut Ui) {
        let t = self.theme.clone();
        let h = header(ui, &t, "SOURCE CONTROL");
        ui.spacing_mut().item_spacing.y = 0.0;
        let Some(g) = self.git.clone() else {
            egui::Frame::NONE.inner_margin(egui::Margin::symmetric(20, 6)).show(ui, |ui| {
                let s = if self.folder.is_some() { "This folder is not a git repository yet." } else { "Open a folder to see its changes." };
                ui.add(egui::Label::new(s).wrap());
                ui.add_space(10.0);
                if let Some(f) = self.folder.clone() {
                    if big_button(ui, &t, "Initialize Repository", true) {
                        match crate::git::run(&f, &["init"]) { Ok(_) => self.refresh_git(), Err(e) => self.toast_error(e) }
                    }
                } else if big_button(ui, &t, "Open Folder", true) { self.run(Cmd::OpenFolder); }
            });
            return;
        };
        if icon_button(ui, Rect::from_center_size(pos2(h.right() - 18.0, h.center().y), vec2(22.0, 22.0)), icon::REFRESH, "Refresh", 14.0, t.dim, &t).clicked() { self.refresh_git(); }
        let staged: Vec<_> = g.entries.iter().filter(|e| e.staged()).cloned().collect();
        let work: Vec<_> = g.entries.iter().filter(|e| e.unstaged()).cloned().collect();
        let mut commit = false;
        egui::Frame::NONE.inner_margin(egui::Margin { left: 16, right: 12, top: 0, bottom: 10 }).show(ui, |ui| {
            let hint = format!("Message ({} to commit)", if cfg!(target_os = "macos") { "⌘Enter" } else { "Ctrl+Enter" });
            let r = ui.add(egui::TextEdit::multiline(&mut self.git_panel.message).id_salt("commit").desired_rows(1).desired_width(f32::INFINITY).hint_text(hint).margin(vec2(6.0, 5.0)));
            if r.has_focus() && ui.input(|i| i.modifiers.command && i.key_pressed(Key::Enter)) { commit = true; }
            ui.add_space(7.0);
            commit |= big_button(ui, &t, if self.git_panel.busy { "Working..." } else { "Commit" }, !self.git_panel.busy && !g.entries.is_empty());
        });
        if commit { self.commit(staged.is_empty()); }
        let mut act: Option<(u8, PathBuf)> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (title, list, is_staged) in [("Staged Changes", &staged, true), ("Changes", &work, false)] {
                if list.is_empty() { continue; }
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                ui.painter().text(pos2(r.left() + 14.0, r.center().y), Align2::CENTER_CENTER, icon::DOWN, theme::icon_font(14.0), t.dim);
                ui.painter().text(pos2(r.left() + 26.0, r.center().y), Align2::LEFT_CENTER, title, theme::bold(12.0), t.text);
                ui.painter().text(pos2(r.right() - 20.0, r.center().y), Align2::CENTER_CENTER, list.len(), FontId::proportional(11.0), t.dim);
                if resp.contains_pointer() {
                    let (ic, tip) = if is_staged { (icon::MINUS, "Unstage All Changes") } else { (icon::PLUS, "Stage All Changes") };
                    if icon_button(ui, Rect::from_center_size(pos2(r.right() - 44.0, r.center().y), vec2(22.0, 20.0)), ic, tip, 14.0, t.dim, &t).clicked() { act = Some((if is_staged { 3 } else { 2 }, PathBuf::new())); }
                }
                for e in list {
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                    let hover = resp.contains_pointer();
                    if hover { ui.painter().rect_filled(r, 0.0, t.hover); }
                    let (m, cy) = (e.letter(is_staged), r.center().y);
                    badge(ui, pos2(r.left() + 31.0, cy), lang::of(Some(&e.path)), &t);
                    let c = mark_color(m, &t);
                    let room = r.width() - 44.0 - if hover { 58.0 } else { 34.0 };
                    let name = fit(ui, &e.path.file_name().unwrap_or_default().to_string_lossy(), FontId::proportional(13.0), t.text, room);
                    let nw = name.size().x;
                    ui.painter().galley(pos2(r.left() + 44.0, cy - name.size().y / 2.0), name, t.text);
                    if m == 'D' { ui.painter().hline(r.left() + 44.0..=r.left() + 44.0 + nw, cy + 1.0, Stroke::new(1.0, t.dim)); }
                    let rel = e.path.strip_prefix(&g.root).unwrap_or(&e.path).parent().unwrap_or(Path::new("")).to_string_lossy().into_owned();
                    if room - nw - 8.0 > 24.0 && !rel.is_empty() {
                        let d = fit(ui, &rel, FontId::proportional(11.5), t.faint, room - nw - 8.0);
                        ui.painter().galley(pos2(r.left() + 52.0 + nw, cy - d.size().y / 2.0 + 0.5), d, t.faint);
                    }
                    ui.painter().text(pos2(r.right() - 20.0, cy), Align2::CENTER_CENTER, m, FontId::proportional(11.5), c);
                    if hover {
                        let (ic, tip) = if is_staged { (icon::MINUS, "Unstage Changes") } else { (icon::PLUS, "Stage Changes") };
                        if icon_button(ui, Rect::from_center_size(pos2(r.right() - 44.0, cy), vec2(22.0, 20.0)), ic, tip, 14.0, t.dim, &t).clicked() { act = Some((u8::from(is_staged), e.path.clone())); continue; }
                    }
                    if resp.clicked() && m != 'D' { act = Some((4, e.path.clone())); }
                }
            }
            if g.entries.is_empty() {
                ui.add_space(4.0);
                ui.horizontal(|ui| { ui.add_space(20.0); ui.label(RichText::new("No changes.").color(t.dim)); });
            }
        });
        let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        if let Some((n, p)) = act {
            let file = p.to_string_lossy().into_owned();
            // A repository without commits has no HEAD to go back to.
            let empty = crate::git::run(&g.root, &["rev-parse", "--verify", "-q", "HEAD"]).is_err();
            let undo = if empty { ["rm", "--cached", "-r", "-q"].as_slice() } else { ["reset", "-q", "HEAD"].as_slice() };
            match n {
                0 => self.git_run(s(&["add", "-A", "--", &file]), ""),
                1 => self.git_run(s(&[undo, &["--", &file]].concat()), ""),
                2 => self.git_run(s(&["add", "-A"]), ""),
                3 => self.git_run(s(&[undo, &["--", "."]].concat()), ""),
                _ => { self.open_file(&p, true); }
            }
        }
    }

    fn commit(&mut self, stage_all: bool) {
        let m = self.git_panel.message.trim().to_string();
        if m.is_empty() { return self.toast_error("Write a commit message first."); }
        if self.git_panel.busy { return; }
        if self.docs.iter().any(|d| d.buf.is_dirty()) { self.toast("Files with unsaved changes are committed as they are on disk."); }
        if stage_all {
            if let Some(root) = self.git.as_ref().map(|g| g.root.clone()) {
                if let Err(e) = crate::git::run(&root, &["add", "-A"]) { return self.toast_error(e); }
            }
        }
        self.git_panel.committing = true;
        self.git_run(vec!["commit".into(), "-m".into(), m], "Committed");
    }
}

/// A search box with its three switches inside.
pub fn search_input(ui: &mut Ui, t: &Theme, id: &str, q: &mut Query, hint: &str) -> egui::Response {
    let r = ui.add(egui::TextEdit::singleline(&mut q.text).id(egui::Id::unique(id)).desired_width(f32::INFINITY).hint_text(hint).margin(egui::Margin { left: 6, right: 74, top: 4, bottom: 4 }));
    let mut x = r.rect.right() - 13.0;
    for (v, ic, tip) in [(&mut q.regex, icon::REGEX, "Use Regular Expression"), (&mut q.word, icon::WORD, "Match Whole Word"), (&mut q.case, icon::CASE, "Match Case")] {
        toggle(ui, t, Rect::from_center_size(pos2(x, r.rect.center().y), vec2(20.0, 20.0)), v, ic, tip);
        x -= 23.0;
    }
    r
}

#[derive(Default)]
pub struct SearchPanel {
    pub query: Query,
    pub focus: bool,
    due: Option<f64>,
    rx: Option<Receiver<FileHits>>,
    results: Vec<FileHits>,
    closed: HashSet<PathBuf>,
    error: Option<String>,
    latest: Arc<AtomicU64>,
}

impl SearchPanel {
    pub fn set(&mut self, text: String) {
        if text != self.query.text { self.query.text = text; self.due = Some(0.0); }
    }
    pub fn clear(&mut self) {
        self.latest.fetch_add(1, Ordering::Relaxed);
        self.rx = None;
        self.results.clear();
        self.closed.clear();
        self.error = None;
        if !self.query.text.is_empty() { self.due = Some(0.0); }
    }
    fn start(&mut self, root: PathBuf, ctx: egui::Context) {
        let id = self.latest.fetch_add(1, Ordering::Relaxed) + 1;
        self.results.clear();
        self.rx = None;
        self.error = None;
        if self.query.text.is_empty() { return; }
        match self.query.compile() {
            Ok(re) => self.rx = Some(search::start(root, re, id, self.latest.clone(), move || ctx.request_repaint())),
            Err(e) => self.error = Some(e),
        }
    }
    fn receive(&mut self) {
        let Some(rx) = &self.rx else { return };
        loop {
            match rx.try_recv() {
                Ok(f) => self.results.push(f),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => { self.rx = None; break; }
            }
        }
    }
}

#[derive(Default)]
pub struct GitPanel {
    pub message: String,
    pub busy: bool,
    pub committing: bool,
}

/// Shows a file in the system's file manager.
fn reveal(p: &Path) {
    let dir = p.parent().unwrap_or(p);
    let mut c = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open"); c.arg("-R").arg(p); c
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("explorer"); c.arg(dir); c
    } else {
        let mut c = std::process::Command::new("xdg-open"); c.arg(dir); c
    };
    let _ = c.spawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn natural_order() {
        let mut v = vec!["file10", "file2", "a", "file2b"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["a", "file2", "file2b", "file10"]);
    }
}
