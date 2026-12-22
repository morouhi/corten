//! Colours, fonts and icons.

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Margin, Stroke};
use std::str::FromStr;
use std::sync::Arc;
use syntect::highlighting::{Color, ScopeSelectors, StyleModifier, Theme as SynTheme, ThemeItem, ThemeSettings};

pub struct Theme {
    pub dark: bool,
    pub editor: Color32,
    pub side: Color32,
    pub tab_inactive: Color32,
    pub border: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub hover: Color32,
    pub selected: Color32,
    pub selection: Color32,
    pub same_word: Color32,
    pub find: Color32,
    pub find_current: Color32,
    pub line_border: Color32,
    pub guide: Color32,
    pub guide_active: Color32,
    pub line_no: Color32,
    pub line_no_active: Color32,
    pub cursor: Color32,
    pub bracket: Color32,
    pub input: Color32,
    pub input_border: Color32,
    pub popup: Color32,
    pub popup_border: Color32,
    pub added: Color32,
    pub modified: Color32,
    pub deleted: Color32,
    pub warn: Color32,
    pub error: Color32,
    pub scroll: Color32,
    pub ansi: [Color32; 16],
    /// Colours for types, constants and function calls.
    pub names: [Color32; 3],
    pub syntax: SynTheme,
}

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
fn alpha(v: u32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied((v >> 16) as u8, (v >> 8) as u8, v as u8, a)
}

/// Text, comment, string, number, keyword, control flow, function, type, variable, constant, tag, attribute, punctuation, escape
type Palette = [u32; 14];

fn syntax(p: Palette, bg: u32) -> SynTheme {
    let c = |v: u32| Color { r: (v >> 16) as u8, g: (v >> 8) as u8, b: v as u8, a: 255 };
    let [text, comment, string, number, keyword, control, func, ty, var, constant, tag, attr, punct, escape] = p;
    // Later and longer selectors win, as in TextMate themes.
    let rules: &[(&str, u32)] = &[
        ("keyword, storage, storage.type, storage.modifier, constant.language, variable.language, support.constant", keyword),
        ("keyword.operator, punctuation.accessor, punctuation.separator, punctuation.terminator, punctuation.section", punct),
        ("keyword.operator.word, keyword.operator.new, keyword.operator.expression", keyword),
        ("keyword.control, keyword.other.using, keyword.other.import", control),
        ("string, punctuation.definition.string, meta.string", string),
        ("string.regexp", escape),
        ("constant.numeric, constant.other.color, keyword.other.unit", number),
        ("constant.character.escape, constant.other.placeholder", escape),
        ("entity.name.function, support.function, variable.function, meta.function-call variable.function, entity.name.macro, support.macro", func),
        ("entity.name.type, entity.name.class, entity.name.struct, entity.name.enum, entity.name.trait, entity.name.impl, entity.name.interface, entity.name.namespace, entity.other.inherited-class, support.type, support.class, storage.type.primitive, support.other.namespace", ty),
        ("variable, variable.parameter, variable.other, support.variable, meta.object-literal.key, support.type.property-name, meta.property-name, entity.name.tag.yaml, meta.mapping.key string, meta.structure.dictionary.key.json string, variable.other.member", var),
        ("variable.language", keyword),
        ("variable.other.constant, constant.other, entity.name.constant", constant),
        ("entity.name.tag", tag),
        ("punctuation.definition.tag", punct),
        ("entity.other.attribute-name", attr),
        ("markup.heading, entity.name.section", keyword),
        ("markup.bold, markup.italic", constant),
        ("markup.raw, markup.inline.raw", string),
        ("markup.underline.link", ty),
        ("markup.inserted", number),
        ("markup.deleted", string),
        ("comment, punctuation.definition.comment", comment),
        ("source, text", text),
    ];
    SynTheme {
        name: None,
        author: None,
        settings: ThemeSettings { foreground: Some(c(text)), background: Some(c(bg)), ..Default::default() },
        scopes: rules
            .iter()
            .map(|(s, v)| ThemeItem {
                scope: ScopeSelectors::from_str(s).expect("valid selector"),
                style: StyleModifier { foreground: Some(c(*v)), background: None, font_style: None },
            })
            .collect(),
    }
}

impl Theme {
    pub fn named(name: &str) -> Arc<Self> {
        Arc::new(if name == "light" { Self::light() } else { Self::dark() })
    }

    fn dark() -> Self {
        Self {
            dark: true,
            editor: hex(0x1f1f1f),
            side: hex(0x181818),
            tab_inactive: hex(0x181818),
            border: hex(0x2b2b2b),
            text: hex(0xcccccc),
            dim: hex(0x9d9d9d),
            faint: hex(0x6e7681),
            accent: hex(0x0078d4),
            on_accent: Color32::WHITE,
            hover: hex(0x2a2d2e),
            selected: hex(0x37373d),
            selection: hex(0x264f78),
            same_word: alpha(0xadd6ff, 38),
            find: alpha(0xea5c00, 85),
            find_current: hex(0x9e6a03),
            line_border: hex(0x282828),
            guide: hex(0x353535),
            guide_active: hex(0x606060),
            line_no: hex(0x6e7681),
            line_no_active: hex(0xcccccc),
            cursor: hex(0xaeafad),
            bracket: hex(0x888888),
            input: hex(0x313131),
            input_border: hex(0x3c3c3c),
            popup: hex(0x222222),
            popup_border: hex(0x454545),
            added: hex(0x73c991),
            modified: hex(0xe2c08d),
            deleted: hex(0xc74e39),
            warn: hex(0xcca700),
            error: hex(0xf85149),
            scroll: alpha(0x797979, 102),
            ansi: [
                hex(0x4d4d4d), hex(0xcd3131), hex(0x0dbc79), hex(0xe5e510), hex(0x2472c8), hex(0xbc3fbc), hex(0x11a8cd), hex(0xe5e5e5),
                hex(0x808080), hex(0xf14c4c), hex(0x23d18b), hex(0xf5f543), hex(0x3b8eea), hex(0xd670d6), hex(0x29b8db), hex(0xffffff),
            ],
            names: [hex(0x4ec9b0), hex(0x4fc1ff), hex(0xdcdcaa)],
            syntax: syntax(
                [0xcccccc, 0x6a9955, 0xce9178, 0xb5cea8, 0x569cd6, 0xc586c0, 0xdcdcaa, 0x4ec9b0, 0x9cdcfe, 0x4fc1ff, 0x569cd6, 0x9cdcfe, 0xcccccc, 0xd7ba7d],
                0x1f1f1f,
            ),
        }
    }

    fn light() -> Self {
        Self {
            dark: false,
            editor: hex(0xffffff),
            side: hex(0xf8f8f8),
            tab_inactive: hex(0xf8f8f8),
            border: hex(0xe5e5e5),
            text: hex(0x3b3b3b),
            dim: hex(0x616161),
            faint: hex(0x767676),
            accent: hex(0x005fb8),
            on_accent: Color32::WHITE,
            hover: hex(0xefefef),
            selected: hex(0xe0e4ea),
            selection: hex(0xadd6ff),
            same_word: alpha(0x575757, 45),
            find: alpha(0xea5c00, 80),
            find_current: hex(0xf8c994),
            line_border: hex(0xeeeeee),
            guide: hex(0xe0e0e0),
            guide_active: hex(0xa8a8a8),
            line_no: hex(0x6e7681),
            line_no_active: hex(0x171184),
            cursor: hex(0x000000),
            bracket: hex(0xa0a0a0),
            input: hex(0xffffff),
            input_border: hex(0xcecece),
            popup: hex(0xf8f8f8),
            popup_border: hex(0xc8c8c8),
            added: hex(0x357a3c),
            modified: hex(0x895503),
            deleted: hex(0xad0707),
            warn: hex(0xbf8803),
            error: hex(0xd1242f),
            scroll: alpha(0x646464, 90),
            ansi: [
                hex(0x000000), hex(0xcd3131), hex(0x107c10), hex(0x949800), hex(0x0451a5), hex(0xbc05bc), hex(0x0598bc), hex(0x555555),
                hex(0x666666), hex(0xcd3131), hex(0x14ce14), hex(0xb5ba00), hex(0x0451a5), hex(0xbc05bc), hex(0x0598bc), hex(0x808080),
            ],
            names: [hex(0x267f99), hex(0x0070c1), hex(0x795e26)],
            syntax: syntax(
                [0x3b3b3b, 0x008000, 0xa31515, 0x098658, 0x0000ff, 0xaf00db, 0x795e26, 0x267f99, 0x001080, 0x0070c1, 0x800000, 0xe50000, 0x3b3b3b, 0xb5651d],
                0xffffff,
            ),
        }
    }

    /// Makes the standard widgets match.
    pub fn apply(&self, ctx: &egui::Context) {
        let mode = if self.dark { egui::Theme::Dark } else { egui::Theme::Light };
        ctx.set_theme(mode);
        let mut v = if self.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        let r = CornerRadius::same(4);
        v.panel_fill = self.side;
        v.window_fill = self.popup;
        v.window_stroke = Stroke::new(1.0, self.popup_border);
        v.window_corner_radius = CornerRadius::same(6);
        v.menu_corner_radius = CornerRadius::same(5);
        v.extreme_bg_color = self.input;
        v.text_edit_bg_color = Some(self.input);
        v.faint_bg_color = self.hover;
        v.hyperlink_color = self.accent;
        v.selection.bg_fill = self.selection;
        v.selection.stroke = Stroke::new(1.0, self.text);
        v.override_text_color = None;
        v.weak_text_color = Some(self.dim);
        v.text_cursor.stroke = Stroke::new(1.5, self.cursor);
        v.popup_shadow = egui::Shadow { offset: [0, 3], blur: 12, spread: 0, color: Color32::from_black_alpha(if self.dark { 110 } else { 40 }) };
        v.window_shadow = v.popup_shadow;
        for (w, bg, fg) in [
            (&mut v.widgets.noninteractive, self.side, self.text),
            (&mut v.widgets.inactive, Color32::TRANSPARENT, self.text),
            (&mut v.widgets.hovered, self.hover, self.text),
            (&mut v.widgets.active, self.selected, self.text),
            (&mut v.widgets.open, self.hover, self.text),
        ] {
            w.bg_fill = bg;
            w.weak_bg_fill = bg;
            w.fg_stroke = Stroke::new(1.0, fg);
            w.bg_stroke = Stroke::NONE;
            w.corner_radius = r;
            w.expansion = 0.0;
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.border);
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, self.input_border);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, self.input_border);
        v.widgets.active.bg_stroke = Stroke::new(1.0, self.accent);
        ctx.set_visuals_of(mode, v);
        ctx.style_mut_of(mode, |s| {
            use egui::TextStyle::*;
            s.text_styles = [
                (Small, FontId::proportional(11.0)),
                (Body, FontId::proportional(13.0)),
                (Button, FontId::proportional(13.0)),
                (Heading, FontId::new(20.0, FontFamily::Proportional)),
                (Monospace, FontId::monospace(13.0)),
            ]
            .into();
            s.spacing.item_spacing = egui::vec2(6.0, 4.0);
            s.spacing.button_padding = egui::vec2(8.0, 3.0);
            s.spacing.menu_margin = Margin::same(5);
            s.interaction.selectable_labels = false;
            s.interaction.tooltip_delay = 0.5;
        });
    }
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn install_fonts(ctx: &egui::Context) {
    use egui::{FontData, FontDefinitions};
    let mut f = FontDefinitions::default();
    let mut add = |name: &str, bytes: &'static [u8]| {
        f.font_data.insert(name.into(), Arc::new(FontData::from_static(bytes)));
    };
    add("inter", include_bytes!("../assets/Inter-Regular.ttf"));
    add("inter-bold", include_bytes!("../assets/Inter-SemiBold.ttf"));
    add("mono", include_bytes!("../assets/JetBrainsMonoNL-Regular.ttf"));
    add("lucide", include_bytes!("../assets/lucide.ttf"));
    f.families.entry(FontFamily::Proportional).or_default().insert(0, "inter".into());
    f.families.entry(FontFamily::Monospace).or_default().insert(0, "mono".into());
    let rest = f.families[&FontFamily::Proportional].clone();
    f.families.insert(FontFamily::Name("bold".into()), std::iter::once("inter-bold".to_string()).chain(rest).collect());
    f.families.insert(FontFamily::Name("icons".into()), vec!["lucide".into()]);
    ctx.set_fonts(f);
}

/// Icons from the Lucide font.
pub mod icon {
    pub const FILES: &str = "\u{e0cf}";
    pub const SEARCH: &str = "\u{e151}";
    pub const BRANCH: &str = "\u{e0e2}";
    pub const SETTINGS: &str = "\u{e154}";
    pub const RIGHT: &str = "\u{e06f}";
    pub const DOWN: &str = "\u{e06d}";
    pub const CLOSE: &str = "\u{e1b2}";
    pub const PLUS: &str = "\u{e13d}";
    pub const MINUS: &str = "\u{e11c}";
    pub const TRASH: &str = "\u{e18e}";
    pub const FILE: &str = "\u{e0c0}";
    pub const FILE_PLUS: &str = "\u{e0c9}";
    pub const FOLDER: &str = "\u{e0d7}";
    pub const FOLDER_PLUS: &str = "\u{e0d9}";
    pub const REFRESH: &str = "\u{e145}";
    pub const COLLAPSE: &str = "\u{e3fc}";
    pub const TERMINAL: &str = "\u{e20a}";
    pub const PANEL_LEFT: &str = "\u{e12a}";
    pub const PANEL_BOTTOM: &str = "\u{e42c}";
    pub const CASE: &str = "\u{e3d9}";
    pub const WORD: &str = "\u{e3df}";
    pub const REGEX: &str = "\u{e1fc}";
    pub const UP_ARROW: &str = "\u{e04a}";
    pub const DOWN_ARROW: &str = "\u{e042}";
    pub const REPLACE: &str = "\u{e3db}";
    pub const REPLACE_ALL: &str = "\u{e3dc}";
    pub const CHECK: &str = "\u{e06c}";
    pub const WARN: &str = "\u{e193}";
    pub const ERROR: &str = "\u{e084}";
    pub const SPARKLES: &str = "\u{e412}";
    pub const MENTION: &str = "\u{e04e}";
    pub const RESTART: &str = "\u{e149}";
    pub const COMMAND: &str = "\u{e09a}";
}
