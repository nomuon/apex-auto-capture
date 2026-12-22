//! 部品。どれも「見たまま触れる」こと、キーボードで動くこと、フォーカスが見えることを守る。
use crate::icons::{draw, Icon};
use crate::theme::*;
use apexclip::config::tr;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, DragValue, Id, Key, Rect, Response, Sense, Stroke, StrokeKind, Ui,
    Vec2, WidgetInfo, Role,
};
use std::hash::Hash;

pub fn focus_ring(ui: &Ui, r: &Response, rect: Rect) {
    if r.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.0), R + 2, Stroke::new(2.0, FOCUS), StrokeKind::Outside);
    }
}

pub fn text(ui: &Ui, pos: egui::Pos2, a: Align2, s: impl ToString, size: f32, c: Color32) -> Rect {
    ui.painter().text(pos, a, s, body(size), c)
}
pub fn text_b(ui: &Ui, pos: egui::Pos2, a: Align2, s: impl ToString, size: f32, c: Color32) -> Rect {
    ui.painter().text(pos, a, s, bold(size), c)
}
pub fn width(ui: &Ui, s: &str, f: egui::FontId) -> f32 {
    ui.painter().layout_no_wrap(s.into(), f, TEXT).size().x
}

/// 幅に収まらなければ真ん中を省く (パスと拡張子の両端が読めるように)。
pub fn elide(ui: &Ui, s: &str, size: f32, max: f32) -> String {
    if width(ui, s, body(size)) <= max {
        return s.into();
    }
    let c: Vec<char> = s.chars().collect();
    let (mut lo, mut hi) = (0, c.len());
    let cut = |n: usize| -> String {
        let tail = n / 2;
        c[..n - tail].iter().chain(&['…']).chain(&c[c.len() - tail..]).collect()
    };
    while lo < hi {
        let m = (lo + hi).div_ceil(2);
        if width(ui, &cut(m), body(size)) <= max {
            lo = m
        } else {
            hi = m - 1
        }
    }
    cut(lo)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Primary,
    Plain,
    Ghost,
    Danger,
}

pub struct Btn<'a> {
    pub icon: Option<Icon>,
    pub label: &'a str,
    /// 読み上げとツールチップ
    pub tip: &'a str,
    /// ラベルの右に小さく出すキー名
    pub key: &'a str,
    pub look: Look,
    pub enabled: bool,
    pub on: bool,
}
impl Default for Btn<'_> {
    fn default() -> Self {
        Self { icon: None, label: "", tip: "", key: "", look: Look::Plain, enabled: true, on: false }
    }
}

impl Btn<'_> {
    pub fn width(&self, ui: &Ui, h: f32) -> f32 {
        let fs = if h >= 44.0 { 16.0 } else { 14.0 };
        let mut w = if self.label.is_empty() { 0.0 } else { width(ui, self.label, bold(fs)) + 28.0 };
        if self.icon.is_some() {
            w += if self.label.is_empty() { h } else { 26.0 };
        }
        if !self.key.is_empty() {
            w += width(ui, self.key, body(12.0)) + 22.0;
        }
        w
    }
    pub fn at(self, ui: &mut Ui, rect: Rect, id: impl Hash + std::fmt::Debug) -> Response {
        let id = ui.make_persistent_id(id);
        let r = ui.interact(rect, id, if self.enabled { Sense::click() } else { Sense::hover() });
        let name = if self.tip.is_empty() { self.label } else { self.tip };
        r.widget_info(|| WidgetInfo::labeled(Role::Button, self.enabled, name));
        let hot = self.enabled && (r.hovered() || r.is_pointer_button_down_on());
        let (bg, fg) = match self.look {
            _ if !self.enabled => (if self.look == Look::Ghost { Color32::TRANSPARENT } else { SURFACE }, MUTED.gamma_multiply(0.75)),
            Look::Primary => (if hot { KEEP_HI } else { KEEP }, INK),
            Look::Danger => (if hot { Color32::from_rgb(0xFF, 0xA6, 0x96) } else { BAD }, INK),
            Look::Plain => (if hot { HOVER } else { RAISED }, TEXT),
            Look::Ghost => (if hot { HOVER } else { Color32::TRANSPARENT }, if hot || self.on { TEXT } else { MUTED }),
        };
        let p = ui.painter();
        p.rect_filled(rect, R, bg);
        if self.enabled && r.is_pointer_button_down_on() {
            p.rect_filled(rect, R, Color32::from_black_alpha(40));
        }
        let h = rect.height();
        let fs = if h >= 44.0 { 16.0 } else { 14.0 };
        let is = (h * 0.5).clamp(16.0, 24.0);
        if self.label.is_empty() {
            if let Some(i) = self.icon {
                draw(p, i, rect.center(), is, fg);
            }
        } else {
            let lw = width(ui, self.label, bold(fs));
            let kw = if self.key.is_empty() { 0.0 } else { width(ui, self.key, body(12.0)) + 22.0 };
            let iw = if self.icon.is_some() { 26.0 } else { 0.0 };
            let mut x = rect.center().x - (lw + kw + iw) / 2.0;
            if let Some(i) = self.icon {
                draw(p, i, pos2(x + 9.0, rect.center().y), 18.0, fg);
                x += iw;
            }
            text_b(ui, pos2(x, rect.center().y), Align2::LEFT_CENTER, self.label, fs, fg);
            if kw > 0.0 {
                let k = Rect::from_center_size(pos2(x + lw + 10.0 + (kw - 10.0) / 2.0, rect.center().y), vec2(kw - 10.0, 20.0));
                p.rect_stroke(k, 5, Stroke::new(1.0, fg), StrokeKind::Inside);
                text(ui, k.center(), Align2::CENTER_CENTER, self.key, 12.0, fg);
            }
        }
        focus_ring(ui, &r, rect);
        let r = if self.enabled { r.on_hover_cursor(CursorIcon::PointingHand) } else { r };
        if self.tip.is_empty() {
            r
        } else {
            r.on_hover_text(self.tip)
        }
    }
}

/// 入 = 右に寄った琥珀色 + チェック。色だけに頼らない。
pub fn toggle(ui: &mut Ui, rect: Rect, id: impl Hash + std::fmt::Debug, on: &mut bool, name: &str) -> Response {
    let id = ui.make_persistent_id(id);
    let mut r = ui.interact(rect, id, Sense::click());
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, *on, name));
    let t = ui.ctx().animate_bool(id, *on);
    let b = Rect::from_center_size(rect.center(), vec2(40.0, 22.0));
    let p = ui.painter();
    p.rect(b, 11, if *on { KEEP } else { BG }, Stroke::new(1.5, if *on { KEEP } else { EDGE }), StrokeKind::Inside);
    let c = pos2(egui::lerp(b.left() + 11.0..=b.right() - 11.0, t), b.center().y);
    p.circle_filled(c, 7.5, if *on { INK } else { EDGE });
    focus_ring(ui, &r, b);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// 択一。選択中は面の明るさと太字で示す。
pub fn segmented(ui: &mut Ui, rect: Rect, id: &str, items: &[(Option<Icon>, &str, &str)], sel: usize) -> Option<usize> {
    ui.painter().rect_filled(rect, R, SURFACE);
    let w = rect.width() / items.len() as f32;
    let mut out = None;
    for (i, (icon, label, sub)) in items.iter().enumerate() {
        let c = Rect::from_min_size(rect.min + vec2(w * i as f32, 0.0), vec2(w, rect.height())).shrink(3.0);
        let r = ui.interact(c, ui.make_persistent_id((id, i)), Sense::click());
        let on = i == sel;
        r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, format!("{label} {sub}")));
        if r.clicked() {
            out = Some(i);
        }
        let p = ui.painter();
        if on || r.hovered() {
            p.rect_filled(c, 6, if on { HOVER } else { RAISED });
        }
        let fg = if on || r.hovered() { TEXT } else { MUTED };
        let f = if on { bold(14.0) } else { body(14.0) };
        let lw = if label.is_empty() { 0.0 } else { width(ui, label, f.clone()) };
        let iw = match (icon, label.is_empty()) {
            (Some(_), true) => 18.0,
            (Some(_), false) => 26.0,
            _ => 0.0,
        };
        let cy = c.center().y - if sub.is_empty() { 0.0 } else { 8.0 };
        let x = c.center().x - (lw + iw) / 2.0;
        if let Some(i) = icon {
            draw(p, *i, pos2(x + 9.0, cy), 18.0, fg);
        }
        p.text(pos2(x + iw, cy), Align2::LEFT_CENTER, label, f, fg);
        if !sub.is_empty() {
            text(ui, pos2(c.center().x, cy + 17.0), Align2::CENTER_CENTER, sub, 12.0, if on { TEXT } else { MUTED });
        }
        focus_ring(ui, &r, c.shrink(2.0));
        r.on_hover_cursor(CursorIcon::PointingHand);
    }
    out
}

/// [−] 3 [+]
pub fn stepper(ui: &mut Ui, rect: Rect, id: &str, v: &mut u32, lo: u32, hi: u32, name: &str) {
    let h = rect.height();
    let l = Rect::from_min_size(rect.min, Vec2::splat(h));
    let r = Rect::from_min_size(pos2(rect.right() - h, rect.top()), Vec2::splat(h));
    let dn = format!("{name} −1");
    let up = format!("{name} +1");
    if (Btn { icon: Some(Icon::Minus), tip: &dn, enabled: *v > lo, ..Default::default() }).at(ui, l, (id, "dec")).clicked() {
        *v -= 1;
    }
    if (Btn { icon: Some(Icon::Plus), tip: &up, enabled: *v < hi, ..Default::default() }).at(ui, r, (id, "inc")).clicked() {
        *v += 1;
    }
    text_b(ui, rect.center(), Align2::CENTER_CENTER, *v, 15.0, TEXT);
}

pub fn number(ui: &mut Ui, rect: Rect, v: &mut u32, lo: u32, hi: u32, suffix: &str, tip: &str) -> Response {
    ui.push_id((tip, rect.left() as i32, rect.top() as i32), |ui| {
        ui.place(rect, DragValue::new(v).range(lo..=hi).speed(0.25).suffix(suffix).update_while_editing(false))
    })
    .inner
    .on_hover_text(tip)
}

// ---- 前後の秒数 ----

const PRE: f32 = apexclip::config::MAX_PRE_S as f32;
const POST: f32 = apexclip::config::MAX_POST_S as f32;

/// 平方根目盛り。短い秒数ほど細かく動かせる。前後で同じ縮尺。
pub struct Scale {
    pub zero: f32,
    k: f32,
}
impl Scale {
    pub fn new(track: Rect) -> Self {
        let k = track.width() / (PRE.sqrt() + POST.sqrt());
        Self { zero: track.left() + PRE.sqrt() * k, k }
    }
    pub fn x(&self, s: f32) -> f32 {
        self.zero + s.signum() * s.abs().sqrt() * self.k
    }
    fn s(&self, x: f32) -> f32 {
        let d = (x - self.zero) / self.k;
        d.signum() * d * d
    }
}

fn snap(s: f32, max: u32) -> u32 {
    let s = s.max(0.0);
    let step = if s < 12.0 { 1.0 } else if s < 60.0 { 5.0 } else { 10.0 };
    ((s / step).round() * step).min(max as f32) as u32
}

fn nudge(v: u32, d: i32, max: u32) -> u32 {
    let step = if v < 10 || (v == 10 && d < 0) { 1 } else { 5 };
    (v as i32 + d * step).clamp(0, max as i32) as u32
}

/// 帯の左端 = 何秒前から / 右端 = 何秒後まで。端をつかむか、好きな所を押す。
pub fn range(ui: &mut Ui, track: Rect, id: &str, pre: &mut u32, post: &mut u32, on: bool, name: &str) {
    let sc = Scale::new(track);
    let base = ui.make_persistent_id((id, "range"));
    let bar = Rect::from_center_size(track.center(), vec2(track.width(), 8.0));
    let (old_pre, old_post) = (*pre, *post);

    let all = ui.interact(track, base, Sense::click_and_drag() - Sense::FOCUSABLE);
    let hs = [("pre", -(*pre as f32), apexclip::config::MAX_PRE_S), ("post", *post as f32, apexclip::config::MAX_POST_S)];
    let grips = hs.map(|(n, s, _)| {
        let r = Rect::from_center_size(pos2(sc.x(s), track.center().y), vec2(22.0, track.height()));
        ui.interact(r, base.with(n), Sense::click_and_drag())
    });
    // 何もない所を押したら、イベントのどちら側かで動かす端が決まる
    let mem = base.with("side");
    if let Some(p) = all.interact_pointer_pos() {
        if all.is_pointer_button_down_on() || all.dragged() {
            let fresh = ui.input(|i| i.pointer.any_pressed());
            let side = if fresh { None } else { ui.data(|d| d.get_temp::<bool>(mem)) }.unwrap_or(p.x < sc.zero);
            ui.data_mut(|d| d.insert_temp(mem, side));
            if side {
                *pre = snap(-sc.s(p.x), apexclip::config::MAX_PRE_S);
            } else {
                *post = snap(sc.s(p.x), apexclip::config::MAX_POST_S);
            }
        }
    }
    for (i, g) in grips.iter().enumerate() {
        let (v, max, dir) = if i == 0 { (&mut *pre, hs[0].2, -1.0) } else { (&mut *post, hs[1].2, 1.0) };
        if g.dragged() {
            if let Some(p) = g.interact_pointer_pos() {
                *v = snap(sc.s(p.x) * dir, max);
            }
        }
        if g.has_focus() {
            arrows(ui, g.id);
            let d = ui.input(|i| i.num_presses(Key::ArrowRight) as i32 - i.num_presses(Key::ArrowLeft) as i32);
            if d != 0 {
                *v = nudge(*v, d * dir as i32, max);
            }
        }
    }
    if *pre + *post == 0 {
        // 長さ 0 のクリップは作れない
        if old_pre > 0 { *pre = 1 } else if old_post > 0 { *post = 1 } else { *pre = 5 }
    }

    let p = ui.painter();
    let c = if on { KEEP } else { EDGE };
    p.rect_filled(Rect::from_center_size(bar.center(), vec2(bar.width(), 4.0)), 2, if on { LINE } else { RAISED });
    let band = Rect::from_x_y_ranges(sc.x(-(*pre as f32))..=sc.x(*post as f32), bar.y_range());
    if on {
        p.rect_filled(band, 4, KEEP);
    } else {
        p.rect(band, 4, SURFACE, Stroke::new(1.5, EDGE), StrokeKind::Inside);
    }
    // その瞬間 = 細い縦線
    p.vline(sc.zero, track.center().y - 13.0..=track.center().y + 13.0, Stroke::new(2.0, TEXT));
    for (i, g) in grips.iter().enumerate() {
        let x = if i == 0 { band.left() } else { band.right() };
        let hot = g.hovered() || g.dragged() || g.has_focus();
        let r = Rect::from_center_size(pos2(x, track.center().y), Vec2::splat(if hot { 20.0 } else { 18.0 }));
        p.circle(r.center(), r.width() / 2.0, if hot { TEXT } else { c }, Stroke::new(3.0, RAISED));
        focus_ring(ui, g, r);
        let v = if i == 0 { *pre } else { *post };
        g.widget_info(|| WidgetInfo::slider(true, v as f64, format!("{name} {}", if i == 0 { tr("前", "before") } else { tr("後", "after") })));
        g.clone().on_hover_and_drag_cursor(CursorIcon::ResizeHorizontal);
        if g.dragged() || all.dragged() && (i == 0) == ui.data(|d| d.get_temp::<bool>(mem)).unwrap_or(true) {
            // 動かしている間は指の真上に値を出す
            let t = secs(v);
            let q = Rect::from_center_size(pos2(x, track.top() - 8.0), vec2(width(ui, &t, bold(14.0)) + 16.0, 24.0));
            let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, base));
            p.rect_filled(q, 6, TEXT);
            p.text(q.center(), Align2::CENTER_CENTER, t, bold(14.0), INK);
        }
    }
    all.on_hover_cursor(CursorIcon::PointingHand);
}

/// 矢印キーを egui のフォーカス移動に取られないようにする。
fn arrows(ui: &Ui, id: Id) {
    ui.memory_mut(|m| {
        m.set_focus_lock_filter(id, egui::EventFilter { horizontal_arrows: true, vertical_arrows: false, ..Default::default() })
    });
}

pub fn secs(s: u32) -> String {
    if s >= 60 && s % 60 == 0 {
        tr(format!("{}分", s / 60), format!("{} min", s / 60))
    } else {
        tr(format!("{s}秒"), format!("{s}s"))
    }
}

pub fn clock(s: f32) -> String {
    let s = s.round().max(0.0) as u32;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

pub fn bytes(b: u64) -> String {
    let m = b as f64 / 1e6;
    if m >= 1000.0 {
        format!("{:.1} GB", m / 1000.0)
    } else if m >= 10.0 {
        format!("{m:.0} MB")
    } else {
        format!("{m:.1} MB")
    }
}

// ---- いまの量 + 動かせる境目 (音量・容量で共通) ----

/// level/limit は 0..=1。limit が動いたら Some(新しい値)。step はキー 1 回分。
#[allow(clippy::too_many_arguments)]
pub fn gauge(ui: &mut Ui, track: Rect, id: &str, level: f32, solid: f32, limit: f32, step: f32, on: bool, name: &str) -> Option<f32> {
    let base = ui.make_persistent_id((id, "gauge"));
    let all = ui.interact(track, base, Sense::click_and_drag());
    let x = |t: f32| egui::lerp(track.x_range(), t.clamp(0.0, 1.0));
    let mut new = None;
    if all.is_pointer_button_down_on() || all.dragged() {
        if let Some(p) = all.interact_pointer_pos() {
            new = Some(((p.x - track.left()) / track.width()).clamp(0.0, 1.0));
        }
    }
    if all.has_focus() {
        arrows(ui, base);
        let d = ui.input(|i| i.num_presses(Key::ArrowRight) as i32 - i.num_presses(Key::ArrowLeft) as i32);
        if d != 0 {
            new = Some((limit + d as f32 * step).clamp(0.0, 1.0));
        }
    }
    let limit = new.unwrap_or(limit);
    all.widget_info(|| WidgetInfo::slider(true, limit as f64, name));
    let bar = Rect::from_center_size(track.center(), vec2(track.width(), 8.0));
    let p = ui.painter();
    p.rect_filled(bar, 4, BG);
    let over = level >= limit;
    let fill = |a: f32, b: f32, c: Color32| {
        if b > a {
            p.rect_filled(Rect::from_x_y_ranges(x(a)..=x(b), bar.y_range()), 4, c);
        }
    };
    fill(0.0, level, if !on { EDGE } else { LIVE });
    if over && on {
        fill(limit, level, KEEP);
    }
    // 保護分は斜線
    if solid > 0.0 {
        let r = Rect::from_x_y_ranges(x(0.0)..=x(solid.min(level)), bar.y_range());
        fill(0.0, solid.min(level), KEEP);
        let q = p.with_clip_rect(r.intersect(p.clip_rect()));
        let mut hx = r.left() - 14.0;
        while hx < r.right() {
            q.line_segment([pos2(hx, r.bottom()), pos2(hx + 14.0, r.top())], Stroke::new(2.0, INK.gamma_multiply(0.45)));
            hx += 7.0;
        }
    }
    let hot = all.hovered() || all.dragged() || all.has_focus();
    let r = Rect::from_center_size(pos2(x(limit), track.center().y), Vec2::splat(if hot { 20.0 } else { 18.0 }));
    p.circle(r.center(), r.width() / 2.0, if hot { TEXT } else if on { KEEP } else { EDGE }, Stroke::new(3.0, RAISED));
    focus_ring(ui, &all, r);
    all.on_hover_and_drag_cursor(CursorIcon::ResizeHorizontal);
    new
}
