//! Things shown above the editor: palette, find box and questions.

use crate::app::{badge, icon_button, After, App, NAME};
use crate::buffer::EditKind;
use crate::commands::{keys_text, Cmd, COMMANDS};
use crate::panels::search_input;
use crate::search::{fuzzy, Query};
use crate::theme::{self, icon, Theme};
use crate::lang;
use eframe::egui::{self, pos2, vec2, Align2, FontId, Frame, Key, Margin, Rect, RichText, Sense, Stroke, StrokeKind, Ui};
use std::path::{Path, PathBuf};

// ---- palette ---------------------------------------------------------------------------------

pub struct Palette {
    text: String,
    picked: usize,
    started: bool,
    cache: Option<(String, usize, Vec<Item>)>,
}

#[derive(Clone)]
struct Item {
    text: String,
    marks: Vec<usize>,
    does: Does,
}

#[derive(Clone)]
enum Does { Run(Cmd), Open(PathBuf), Line(usize, usize), Nothing }

impl Palette {
    pub fn new(text: &str) -> Self {
        Self { text: text.into(), picked: 0, started: false, cache: None }
    }
}

impl App {
    fn palette_items(&self, text: &str) -> Vec<Item> {
        let limit = 200;
        if let Some(q) = text.strip_prefix('>') {
            let mut v: Vec<_> = COMMANDS
                .iter()
                .filter(|c| c.cmd != Cmd::Palette)
                .filter_map(|c| fuzzy(q, c.title).map(|(s, m)| (s, Item { text: c.title.into(), marks: m, does: Does::Run(c.cmd) })))
                .collect();
            v.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.text.cmp(&b.1.text)));
            return v.into_iter().map(|x| x.1).collect();
        }
        if let Some(q) = text.strip_prefix(':') {
            let Some(d) = self.docs.get(self.active) else { return vec![] };
            let mut n = q.split([':', ',']).map(|s| s.trim().parse::<usize>().ok());
            let total = d.buf.line_count();
            return vec![match (n.next().flatten(), n.next().flatten()) {
                (Some(l), c) => Item { text: format!("Go to line {}{}", l.clamp(1, total), c.map_or(String::new(), |c| format!(", column {c}"))), marks: vec![], does: Does::Line(l.clamp(1, total) - 1, c.unwrap_or(1).max(1) - 1) },
                _ => Item { text: format!("Type a line number between 1 and {total}"), marks: vec![], does: Does::Nothing },
            }];
        }
        let root = self.folder.clone().unwrap_or_default();
        if text.trim().is_empty() {
            // Open files first, most useful when switching back and forth.
            let mut v: Vec<Item> = self.docs.iter().filter_map(|d| d.path.clone()).map(|p| Item { text: self.short(&p), marks: vec![], does: Does::Open(p) }).collect();
            let seen: Vec<String> = v.iter().map(|i| i.text.clone()).collect();
            v.extend(self.files.iter().filter(|f| !seen.contains(f)).take(60).map(|f| Item { text: f.clone(), marks: vec![], does: Does::Open(root.join(f)) }));
            return v;
        }
        let mut v: Vec<_> = self.files.iter().filter_map(|f| fuzzy(text, f).map(|(s, m)| (s, f, m))).collect();
        v.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.len().cmp(&b.1.len())).then_with(|| a.1.cmp(b.1)));
        v.into_iter().take(limit).map(|(_, f, m)| Item { text: f.clone(), marks: m, does: Does::Open(root.join(f)) }).collect()
    }

    pub fn palette_view(&mut self, ui: &mut Ui) {
        let Some(mut p) = self.palette.take() else { return };
        let t = self.theme.clone();
        let screen = ui.ctx().content_rect();
        let w = 600.0f32.min(screen.width() - 40.0);
        let mut done: Option<Does> = None;
        let mut close = false;
        let (up, down, enter, esc) = ui.ctx().input_mut(|i| {
            let n = egui::Modifiers::NONE;
            (i.consume_key(n, Key::ArrowUp), i.consume_key(n, Key::ArrowDown), i.consume_key(n, Key::Enter), i.consume_key(n, Key::Escape))
        });
        let area = egui::Area::new(egui::Id::unique("palette")).order(egui::Order::Foreground).fixed_pos(pos2(screen.center().x - w / 2.0, screen.top() + 5.0)).show(ui.ctx(), |ui| {
            Frame::NONE.fill(t.popup).stroke(Stroke::new(1.0, t.popup_border)).corner_radius(6.0).inner_margin(Margin::same(6)).shadow(ui.visuals().popup_shadow).show(ui, |ui| {
                ui.set_width(w - 12.0);
                let id = egui::Id::unique("palette-text");
                let r = ui.add(egui::TextEdit::singleline(&mut p.text).id(id).desired_width(f32::INFINITY).margin(vec2(7.0, 5.0)).hint_text("Search files by name (type > for commands, : for a line)"));
                if !p.started {
                    p.started = true;
                    r.request_focus();
                    let mut st = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
                    let n = egui::text::CCursor::new(p.text.chars().count());
                    st.cursor.set_char_range(Some(egui::text::CCursorRange::one(n)));
                    st.store(ui.ctx(), id);
                }
                if r.changed() { p.picked = 0; }
                if p.cache.as_ref().is_none_or(|c| c.0 != p.text || c.1 != self.files.len()) {
                    p.cache = Some((p.text.clone(), self.files.len(), self.palette_items(&p.text)));
                }
                let items = &p.cache.as_ref().expect("just filled").2;
                let n = items.len();
                if n > 0 {
                    if down { p.picked = (p.picked + 1) % n; }
                    if up { p.picked = (p.picked + n - 1) % n; }
                    p.picked = p.picked.min(n - 1);
                }
                ui.add_space(4.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                if n == 0 {
                    let s = if self.folder.is_none() && !p.text.starts_with('>') { "Open a folder to search its files" } else { "No matching results" };
                    ui.horizontal(|ui| { ui.add_space(8.0); ui.label(RichText::new(s).color(t.dim)); });
                }
                let tall = (screen.height() * 0.55).clamp(110.0, 440.0);
                egui::ScrollArea::vertical().max_height(tall).min_scrolled_height(tall).show(ui, |ui| {
                    for (i, it) in items.iter().enumerate() {
                        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::click());
                        if i == p.picked {
                            ui.painter().rect_filled(r, 3.0, if t.dark { t.accent.gamma_multiply(0.55) } else { t.selected });
                            if up || down { ui.scroll_to_rect(r, None); }
                        } else if resp.hovered() {
                            ui.painter().rect_filled(r, 3.0, t.hover);
                        }
                        if !ui.is_rect_visible(r) { continue; }
                        let cy = r.center().y;
                        let paint = |job: egui::text::LayoutJob, x: f32, room: f32| {
                            let mut job = job;
                            job.wrap = egui::text::TextWrapping::truncate_at_width(room.max(20.0));
                            let g = ui.painter().layout_job(job);
                            let gw = g.size().x;
                            ui.painter().galley(pos2(x, cy - g.size().y / 2.0), g, t.text);
                            x + gw
                        };
                        let marked = |from: usize, to: usize, size: f32, c: egui::Color32| {
                            let mut job = egui::text::LayoutJob::default();
                            for (j, ch) in it.text.chars().enumerate().take(to).skip(from) {
                                let hit = it.marks.contains(&j);
                                let strong = if t.dark { egui::Color32::from_rgb(0x6c, 0xb8, 0xff) } else { t.accent };
                                let f = egui::text::TextFormat { font_id: FontId::proportional(size), color: if hit { strong } else { c }, ..Default::default() };
                                job.append(ch.encode_utf8(&mut [0; 4]), 0.0, f);
                            }
                            job
                        };
                        match &it.does {
                            Does::Open(path) => {
                                badge(ui, pos2(r.left() + 15.0, cy), lang::of(Some(path)), &t);
                                let total = it.text.chars().count();
                                let name = it.text.chars().collect::<Vec<_>>().iter().rposition(|c| matches!(c, '/' | '\\')).map_or(0, |i| i + 1);
                                let x = paint(marked(name, total, 13.0, t.text), r.left() + 29.0, r.width() - 50.0);
                                if name > 0 { paint(marked(0, name - 1, 12.0, t.dim), x + 9.0, r.right() - x - 20.0); }
                            }
                            _ => { paint(marked(0, usize::MAX, 13.0, t.text), r.left() + 9.0, r.width() - 130.0); }
                        }
                        if let Does::Run(c) = &it.does {
                            ui.painter().text(pos2(r.right() - 9.0, cy), Align2::RIGHT_CENTER, keys_text(*c), FontId::proportional(12.0), t.dim);
                        }
                        if resp.clicked() { done = Some(it.does.clone()); }
                    }
                });
                if enter { done = items.get(p.picked).map(|i| i.does.clone()); }
                // Show the line while its number is being typed.
                if r.changed() {
                    if let Some(Does::Line(l, c)) = items.first().map(|i| i.does.clone()) { if let Some(d) = self.docs.get_mut(self.active) { d.goto(l, c); } }
                }
            });
        });
        let outside = ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|q| !area.response.rect.contains(q))) && p.started;
        if esc || outside { close = true; }
        match done {
            Some(Does::Nothing) => self.palette = Some(p),
            Some(d) => {
                self.focus_editor = true;
                match d {
                    Does::Run(c) => self.run(c),
                    Does::Open(f) => { self.open_file(&f, false); }
                    Does::Line(l, c) => if let Some(d) = self.doc() { d.goto(l, c); },
                    Does::Nothing => {}
                }
            }
            None if close => self.focus_editor = true,
            None => self.palette = Some(p),
        }
    }
}

// ---- find -------------------------------------------------------------------------------------

#[derive(Default)]
pub struct FindBar {
    pub open: bool,
    replace_open: bool,
    query: Query,
    with: String,
    focus: bool,
    /// Matches must be looked up again.
    pub stale: bool,
    error: Option<String>,
    from: usize,
}

const FIND_LIMIT: usize = 20_000;

impl FindBar {
    pub fn show(&mut self, selected: String, replace: bool) {
        self.open = true;
        self.focus = true;
        self.stale = true;
        self.replace_open |= replace;
        if !selected.is_empty() && !selected.contains('\n') { self.query.text = selected; }
    }
}

impl App {
    /// Keeps the list of matches in step with the text and the query.
    pub fn update_find(&mut self) {
        let f = &mut self.find;
        if !std::mem::take(&mut f.stale) { return; }
        for (i, d) in self.docs.iter_mut().enumerate() {
            if i != self.active || !f.open { d.view.find.clear(); d.view.find_current = None; }
        }
        let Some(d) = self.docs.get_mut(self.active).filter(|_| f.open) else { return };
        f.error = None;
        d.view.find.clear();
        if !f.query.text.is_empty() {
            match f.query.compile() { Ok(re) => d.view.find = d.buf.find(&re, FIND_LIMIT), Err(e) => f.error = Some(e) }
        }
        let sel = d.buf.primary().range();
        d.view.find_current = d.view.find.iter().position(|r| *r == sel);
    }

    pub fn find_step(&mut self, forward: bool) {
        let Some(d) = self.docs.get_mut(self.active) else { return };
        let n = d.view.find.len();
        if n == 0 { return; }
        let s = d.buf.primary();
        let i = if forward {
            let i = d.view.find.partition_point(|r| r.start < s.end() || (r.start == s.start() && !s.is_empty()));
            if i == n { 0 } else { i }
        } else {
            let i = d.view.find.partition_point(|r| r.start < s.start());
            if i == 0 { n - 1 } else { i - 1 }
        };
        let r = d.view.find[i].clone();
        d.select(r);
        d.view.find_current = Some(i);
    }

    /// While typing, moves to the first match from where the search began.
    fn find_from(&mut self) {
        let from = self.find.from;
        let Some(d) = self.docs.get_mut(self.active) else { return };
        let n = d.view.find.len();
        if n == 0 { return; }
        let i = d.view.find.partition_point(|r| r.start < from) % n;
        let r = d.view.find[i].clone();
        d.select(r);
        d.view.find_current = Some(i);
    }

    fn replace(&mut self, all: bool) {
        self.update_find();
        let Ok(re) = self.find.query.compile() else { return };
        let (q, with) = (self.find.query.clone(), self.find.with.clone());
        let Some(d) = self.docs.get_mut(self.active) else { return };
        if all {
            let edits: Vec<_> = d.buf.find(&re, usize::MAX).into_iter().map(|r| { let s = d.buf.slice(r.clone()); (r, q.replacement(&re, &s, &with)) }).collect();
            let n = edits.len();
            d.buf.apply(edits, EditKind::Other);
            d.preview = false;
            self.find.stale = true;
            self.toast(format!("Replaced {n} occurrence{}", if n == 1 { "" } else { "s" }));
            return;
        }
        if let Some(r) = d.view.find_current.and_then(|i| d.view.find.get(i)).cloned() {
            let s = d.buf.slice(r.clone());
            let new = q.replacement(&re, &s, &with);
            let end = r.start + new.chars().count();
            d.buf.apply(vec![(r, new)], EditKind::Other);
            d.buf.set_sel(crate::buffer::Sel::caret(end));
            d.preview = false;
            self.find.stale = true;
            self.update_find();
        }
        self.find_step(true);
    }

    pub fn find_bar(&mut self, ui: &mut Ui, area: Rect) {
        if !self.find.open || self.docs.is_empty() { return; }
        let t = self.theme.clone();
        let w = 430.0f32.min(area.width() - 24.0);
        let (count, current) = self.docs.get(self.active).map_or((0, None), |d| (d.view.find.len(), d.view.find_current));
        let mut step = None;
        let (mut close, mut one, mut all, mut typed) = (false, false, false, false);
        let before = self.find.query.clone();
        egui::Area::new(egui::Id::unique("find")).order(egui::Order::Middle).fixed_pos(pos2(area.right() - w - 28.0, area.top())).show(ui.ctx(), |ui| {
            Frame::NONE.fill(t.popup).stroke(Stroke::new(1.0, t.popup_border)).corner_radius(egui::CornerRadius { nw: 0, ne: 0, sw: 5, se: 5 }).inner_margin(Margin { left: 24, right: 6, top: 5, bottom: 5 }).shadow(ui.visuals().popup_shadow).show(ui, |ui| {
                ui.set_width(w - 30.0);
                let top = ui.max_rect().min;
                let field = w - 30.0 - 178.0;
                let f = &mut self.find;
                let chevron = Rect::from_min_size(pos2(top.x - 21.0, top.y), vec2(18.0, 26.0));
                if icon_button(ui, chevron, if f.replace_open { icon::DOWN } else { icon::RIGHT }, "Toggle Replace", 14.0, t.dim, &t).clicked() { f.replace_open = !f.replace_open; }
                let r = ui.allocate_ui(vec2(field, 26.0), |ui| search_input(ui, &t, "find-text", &mut f.query, "Find")).inner;
                if std::mem::take(&mut f.focus) {
                    r.request_focus();
                    f.from = self.docs[self.active].buf.primary().start();
                    let mut st = egui::TextEdit::load_state(ui.ctx(), r.id).unwrap_or_default();
                    st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(f.query.text.chars().count()))));
                    st.store(ui.ctx(), r.id);
                }
                if f.error.is_some() || (count == 0 && !f.query.text.is_empty()) { ui.painter().rect_stroke(r.rect, 4.0, Stroke::new(1.0, t.error), StrokeKind::Inside); }
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    step = Some(!ui.input(|i| i.modifiers.shift));
                    r.request_focus();
                }
                let text = match (&f.error, count, current) {
                    (Some(_), ..) => "Invalid".into(),
                    (_, 0, _) => "No results".into(),
                    (_, n, Some(i)) => format!("{} of {n}{}", i + 1, if n >= FIND_LIMIT { "+" } else { "" }),
                    (_, n, None) => format!("? of {n}{}", if n >= FIND_LIMIT { "+" } else { "" }),
                };
                let cy = r.rect.center().y;
                let lab = ui.painter().text(pos2(r.rect.right() + 10.0, cy), Align2::LEFT_CENTER, text, FontId::proportional(12.0), if count == 0 && !f.query.text.is_empty() { t.error } else { t.text });
                if let Some(e) = &f.error { ui.interact(lab, ui.scope_id().with("why"), Sense::hover()).on_hover_text(e); }
                let mut x = top.x + w - 30.0 - 12.0;
                for (n, ic, tip) in [(0, icon::CLOSE, "Close (Escape)"), (1, icon::DOWN_ARROW, "Next Match (Enter)"), (2, icon::UP_ARROW, "Previous Match (Shift+Enter)")] {
                    if icon_button(ui, Rect::from_center_size(pos2(x, cy), vec2(22.0, 22.0)), ic, tip, 14.0, t.dim, &t).clicked() { match n { 0 => close = true, 1 => step = Some(true), _ => step = Some(false) } }
                    x -= 24.0;
                }
                let mut rf = false;
                if f.replace_open {
                    ui.add_space(1.0);
                    let r = ui.allocate_ui(vec2(field, 26.0), |ui| ui.add(egui::TextEdit::singleline(&mut f.with).id(egui::Id::unique("replace-text")).desired_width(f32::INFINITY).hint_text("Replace").margin(vec2(6.0, 4.0)))).inner;
                    rf = r.has_focus();
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) { one = true; r.request_focus(); }
                    let cy = r.rect.center().y;
                    one |= icon_button(ui, Rect::from_center_size(pos2(r.rect.right() + 18.0, cy), vec2(22.0, 22.0)), icon::REPLACE, "Replace (Enter)", 14.0, t.dim, &t).clicked();
                    all |= icon_button(ui, Rect::from_center_size(pos2(r.rect.right() + 44.0, cy), vec2(22.0, 22.0)), icon::REPLACE_ALL, "Replace All", 14.0, t.dim, &t).clicked();
                }
                typed = f.query != before;
                if ui.input(|i| i.key_pressed(Key::Escape)) && (r.has_focus() || r.lost_focus() || rf || ui.memory(|m| m.has_focus(crate::editor::editor_id()) || m.focused().is_none())) { close = true; }
            });
        });
        if typed { self.find.stale = true; self.update_find(); self.find_from(); }
        if let Some(f) = step { self.update_find(); self.find_step(f); }
        if one || all { self.replace(all); }
        if close { self.find.open = false; self.find.stale = true; self.focus_editor = true; self.update_find(); }
    }
}

pub fn toggle(ui: &Ui, t: &Theme, r: Rect, on: &mut bool, ic: &str, tip: &str) {
    let resp = ui.interact(r, ui.scope_id().with(tip), Sense::click());
    if resp.clicked() { *on = !*on; }
    if *on { ui.painter().rect(r, 3.0, t.accent.gamma_multiply(0.35), Stroke::new(1.0, t.accent), StrokeKind::Inside); } else if resp.hovered() { ui.painter().rect_filled(r, 3.0, t.selected); }
    ui.painter().text(r.center(), Align2::CENTER_CENTER, ic, theme::icon_font(14.0), if *on { t.text } else { t.dim });
    resp.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::Default);
}

// ---- questions -----------------------------------------------------------------------------------

#[derive(Clone, PartialEq)]
pub enum Modal {
    Close(u64),
    Quit,
    Overwrite(u64, After),
    Delete(PathBuf),
    About,
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

impl App {
    pub fn modal_view(&mut self, ui: &mut Ui) {
        let Some(m) = self.modal.clone() else { return };
        let t = self.theme.clone();
        let name = |id: u64| self.docs.iter().find(|d| d.id == id).map(|d| d.title()).unwrap_or_default();
        // Title, explanation, buttons. The first button is the default.
        let (title, text, buttons): (String, String, &[&str]) = match &m {
            Modal::Close(id) => (format!("Do you want to save the changes you made to {}?", name(*id)), "Your changes will be lost if you don't save them.".into(), &["Save", "Don't Save", "Cancel"]),
            Modal::Quit => {
                let n: Vec<_> = self.docs.iter().filter(|d| d.buf.is_dirty()).map(|d| d.title()).collect();
                let what = if n.len() == 1 { n[0].clone() } else { format!("{} files", n.len()) };
                (format!("Do you want to save the changes to {what}?"), "Your changes will be lost if you don't save them.".into(), &["Save All", "Don't Save", "Cancel"])
            }
            Modal::Overwrite(id, _) => (format!("{} has changed on disk", name(*id)), "Another program changed this file after you opened it. Saving replaces those changes with yours.".into(), &["Overwrite", "Cancel"]),
            Modal::Delete(p) => (format!("Delete \"{}\"?", file_name(p)), if cfg!(windows) { "You can restore it from the Recycle Bin.".into() } else { "You can restore it from the Trash.".into() }, &["Move to Trash", "Cancel"]),
            Modal::About => (format!("{NAME} {}", env!("CARGO_PKG_VERSION")), "A fast, open source code editor written in Rust.".into(), &["OK"]),
        };
        let mut hit: Option<usize> = None;
        let r = egui::Modal::new(egui::Id::unique("question"))
            .frame(Frame::NONE.fill(t.popup).stroke(Stroke::new(1.0, t.popup_border)).corner_radius(8.0).inner_margin(Margin::same(20)).shadow(ui.visuals().window_shadow))
            .show(ui.ctx(), |ui| {
                ui.set_width(400.0);
                ui.horizontal_top(|ui| {
                    if m != Modal::About { ui.label(RichText::new(icon::WARN).font(theme::icon_font(26.0)).color(t.warn)); ui.add_space(6.0); }
                    ui.vertical(|ui| {
                        ui.add(egui::Label::new(RichText::new(title).font(theme::bold(14.5)).color(t.text)).wrap());
                        ui.add_space(3.0);
                        ui.add(egui::Label::new(RichText::new(text).color(t.dim)).wrap());
                    });
                });
                ui.add_space(16.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for (i, b) in buttons.iter().enumerate().rev() {
                        let main = i == 0;
                        let b = egui::Button::new(RichText::new(*b).color(if main { t.on_accent } else { t.text })).fill(if main { t.accent } else { t.input }).stroke(Stroke::new(1.0, if main { t.accent } else { t.input_border })).min_size(vec2(76.0, 27.0));
                        if ui.add(b).clicked() { hit = Some(i); }
                    }
                });
            });
        if ui.input(|i| i.key_pressed(Key::Enter)) && hit.is_none() { hit = Some(0); }
        if r.should_close() && hit.is_none() { hit = Some(buttons.len() - 1); }
        let Some(i) = hit else { return };
        self.modal = None;
        self.focus_editor = true;
        let find = |app: &App, id: u64| app.docs.iter().position(|d| d.id == id);
        match (m, i) {
            (Modal::Close(id), 0) => if let Some(i) = find(self, id) { self.save(i, After::Close); },
            (Modal::Close(id), 1) => self.close_now(id),
            (Modal::Quit, 0) => {
                // Saves one file and comes back here for the next one.
                if let Some(i) = self.docs.iter().position(|d| d.buf.is_dirty()) { self.save_all_then_quit(i); }
            }
            (Modal::Quit, 1) => self.quit(),
            (Modal::Overwrite(id, after), 0) => if let Some(i) = find(self, id) { self.write(i, after); },
            (Modal::Delete(p), 0) => self.delete(&p),
            _ => {}
        }
    }

    fn save_all_then_quit(&mut self, first: usize) {
        let dirty: Vec<u64> = self.docs.iter().skip(first).filter(|d| d.buf.is_dirty()).map(|d| d.id).collect();
        for id in dirty {
            let Some(i) = self.docs.iter().position(|d| d.id == id) else { continue };
            let last = self.docs.iter().filter(|d| d.buf.is_dirty()).count() == 1;
            self.save(i, if last { After::Quit } else { After::Nothing });
            // A dialog or a question is open; the user answers it first.
            if self.modal.is_some() || self.docs.iter().any(|d| d.id == id && d.buf.is_dirty()) { return; }
        }
    }
}
