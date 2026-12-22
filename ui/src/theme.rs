//! 色・文字・余白。琥珀色は「残るもの」(範囲・保存・保護) だけに使う。
use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke, Vec2};
use std::sync::Arc;

pub const BG: Color32 = Color32::from_rgb(0x0F, 0x18, 0x1C);
pub const SURFACE: Color32 = Color32::from_rgb(0x17, 0x23, 0x29);
pub const RAISED: Color32 = Color32::from_rgb(0x22, 0x32, 0x3A);
pub const HOVER: Color32 = Color32::from_rgb(0x2D, 0x41, 0x4B);
pub const LINE: Color32 = Color32::from_rgb(0x30, 0x45, 0x4F);
/// 操作部品の輪郭 (背景に対して 3:1 以上)
pub const EDGE: Color32 = Color32::from_rgb(0x6A, 0x84, 0x90);
pub const TEXT: Color32 = Color32::from_rgb(0xEA, 0xF2, 0xF3);
pub const MUTED: Color32 = Color32::from_rgb(0x9F, 0xB4, 0xBC);
pub const KEEP: Color32 = Color32::from_rgb(0xF7, 0xBC, 0x52);
pub const KEEP_HI: Color32 = Color32::from_rgb(0xFF, 0xD0, 0x7E);
pub const LIVE: Color32 = Color32::from_rgb(0x5C, 0xD6, 0xB8);
pub const BAD: Color32 = Color32::from_rgb(0xFF, 0x8A, 0x76);
/// 録画の赤い点
pub const REC: Color32 = Color32::from_rgb(0xFF, 0x4D, 0x42);
pub const INK: Color32 = Color32::from_rgb(0x14, 0x1B, 0x1E);
pub const FOCUS: Color32 = Color32::WHITE;

pub const R: u8 = 8;

pub fn body(s: f32) -> FontId {
    FontId::new(s, FontFamily::Proportional)
}
pub fn bold(s: f32) -> FontId {
    FontId::new(s, FontFamily::Name("bold".into()))
}

fn load(cands: &[(&str, u32)]) -> Option<FontData> {
    let win = std::env::var_os("WINDIR").map_or("C:/Windows".into(), std::path::PathBuf::from);
    cands.iter().find_map(|(f, i)| {
        let m = crate::win::map_file(&win.join("Fonts").join(f))?;
        Some(FontData::from_blob(Arc::new(m), *i))
    })
}

pub fn apply(ctx: &egui::Context) {
    let mut f = FontDefinitions::empty();
    let mut order: Vec<String> = vec![];
    // YuGothM.ttc#1 = Yu Gothic UI Regular / YuGothB.ttc#1 = Yu Gothic UI Semibold / meiryo.ttc#2 = Meiryo UI
    let sets: [(&str, &[(&str, u32)]); 3] = [
        ("body", &[("YuGothM.ttc", 1), ("meiryo.ttc", 2), ("msgothic.ttc", 1)]),
        ("bold", &[("YuGothB.ttc", 1), ("meiryob.ttc", 2)]),
        ("latin", &[("segoeui.ttf", 0), ("arial.ttf", 0)]),
    ];
    // 開発用: 日本語を豆腐にして、文字が読めなくても使えるかを確かめる
    let mask = std::env::args().any(|a| a == "--mask");
    for (n, c) in sets {
        if mask && n != "latin" {
            continue;
        }
        if let Some(d) = load(c) {
            f.font_data.insert(n.into(), Arc::new(d));
            order.push(n.into());
        }
    }
    let mut b = order.clone();
    b.sort_by_key(|n| n != "bold");
    f.families.insert(FontFamily::Proportional, order.clone());
    f.families.insert(FontFamily::Monospace, order);
    f.families.insert(FontFamily::Name("bold".into()), b);
    ctx.set_fonts(f);

    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.all_styles_mut(|s| {
        for (_, id) in s.text_styles.iter_mut() {
            *id = body(14.0);
        }
        s.drag_value_text_style = egui::TextStyle::Body;
        s.animation_time = 0.1;
        s.spacing.item_spacing = Vec2::new(8.0, 8.0);
        s.spacing.button_padding = Vec2::new(4.0, 4.0);
        s.spacing.interact_size = Vec2::new(32.0, 28.0);
        s.spacing.menu_margin = Margin::symmetric(10, 7);
        s.interaction.tooltip_delay = 0.35;
        s.interaction.selectable_labels = false;
        let sc = &mut s.spacing.scroll;
        sc.floating = true;
        sc.bar_width = 10.0;
        sc.floating_width = 6.0;
        sc.dormant_handle_opacity = 0.5;
        sc.fade.strength = 0.0;
        let v = &mut s.visuals;
        v.override_text_color = Some(TEXT);
        v.panel_fill = BG;
        v.window_fill = RAISED;
        v.window_stroke = Stroke::new(1.0, EDGE);
        v.window_corner_radius = CornerRadius::same(R);
        v.menu_corner_radius = CornerRadius::same(R);
        v.extreme_bg_color = BG;
        v.text_edit_bg_color = Some(BG);
        v.selection.bg_fill = Color32::from_rgb(0x3D, 0x5F, 0x6D);
        v.selection.stroke = Stroke::new(2.0, FOCUS);
        for (w, bg) in [
            (&mut v.widgets.inactive, RAISED),
            (&mut v.widgets.hovered, HOVER),
            (&mut v.widgets.active, HOVER),
            (&mut v.widgets.open, HOVER),
        ] {
            w.bg_fill = bg;
            w.weak_bg_fill = bg;
            w.expansion = 0.0;
            w.corner_radius = CornerRadius::same(6);
            w.bg_stroke = Stroke::NONE;
            w.fg_stroke = Stroke::new(1.0, TEXT);
        }
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, EDGE);
        v.widgets.active.bg_stroke = Stroke::new(2.0, FOCUS);
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, LINE);
    });
}
