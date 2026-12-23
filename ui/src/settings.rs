//! 設定。普段見えるのは「名前・いまの値・スイッチ」だけ。細かい調整は押した行の下に 1 つだけ開く。
use crate::icons::{draw, Icon};
use crate::theme::*;
use crate::widgets::*;
use crate::{win, App};
use apexclip::config::{tr, EventKind, EventRule, Language, Quality, MAX_POST_S, MAX_PRE_S};
use apexclip::library;
use eframe::egui::{
    self, pos2, vec2, Align2, Event, Key, Modifiers, Rect, Role, ScrollArea, Sense, Shape, Stroke, StrokeKind, TextEdit, Ui,
    WidgetInfo,
};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver, Sender};

/// 細かい調整を開ける行
#[derive(Clone, Copy, PartialEq, Debug)]
enum Open {
    Event(EventKind),
    Limit,
    Name,
}

pub struct State {
    /// 割り当て待ちのキー (0 = 保存, 1 = 一時停止)
    pub capture: Option<usize>,
    /// 受け付けられなかった理由
    reject: Option<&'static str>,
    picked: (Sender<PathBuf>, Receiver<PathBuf>),
    open: Option<Open>,
}
impl Default for State {
    fn default() -> Self {
        Self { capture: None, reject: None, picked: channel(), open: None }
    }
}

fn name(k: EventKind, n: u32) -> String {
    match k {
        EventKind::Knock => tr("ノックした", "Knocked an enemy").into(),
        EventKind::Kill => tr("キルした", "Got a kill").into(),
        EventKind::Knocked => tr("ノックされた", "Got knocked").into(),
        EventKind::Killed => tr("キルされた", "Got killed").into(),
        EventKind::KillLeader => tr("キルリーダーになった", "Became kill leader").into(),
        EventKind::Champion => tr("チャンピオン", "Champion").into(),
        EventKind::Placement => tr(format!("{n}位以内"), format!("Top {n}")),
        EventKind::KillCount => tr(format!("{n}キル以上"), format!("{n}+ kills")),
        EventKind::Voice => tr("大きな声", "Loud voice").into(),
        EventKind::Manual => tr("手動キャプチャ", "Manual capture").into(),
        EventKind::FullMatch => tr("すべての試合", "Every match").into(),
    }
}

fn span(e: &EventRule) -> String {
    match (e.whole_match, e.pre_s, e.post_s) {
        (true, ..) => tr("試合全体", "Whole match").into(),
        (_, a, 0) => tr(format!("前{a}秒"), format!("{a}s before")),
        (_, 0, b) => tr(format!("後{b}秒"), format!("{b}s after")),
        (_, a, b) => tr(format!("前{a}秒・後{b}秒"), format!("{a}s before, {b}s after")),
    }
}

/// 押されたキーを "Ctrl+Alt+S" の形にする。Err は単独では使えないキー。
pub fn key_name(k: Key, m: Modifiers) -> Result<String, &'static str> {
    let n = k.name();
    let f = n.len() > 1 && n.starts_with('F') && n[1..].parse::<u32>().is_ok();
    let alone = f || matches!(k, Key::Insert | Key::Home | Key::End | Key::PageUp | Key::PageDown);
    if !(alone || n.len() == 1 && n.chars().all(|c| c.is_ascii_alphanumeric())) {
        return Err(tr("使えないキーです", "Key not allowed"));
    }
    if !alone && !m.ctrl && !m.alt {
        return Err(tr("Ctrl か Alt と一緒に", "Add Ctrl or Alt"));
    }
    let mut s = String::new();
    for (on, t) in [(m.ctrl, "Ctrl+"), (m.alt, "Alt+"), (m.shift, "Shift+")] {
        if on {
            s += t;
        }
    }
    Ok(s + n)
}

/// 割り当て待ちの間は、押されたキーを他の部品に渡さない。
pub fn capture_keys(app: &mut App, ctx: &egui::Context) {
    let Some(which) = app.settings.capture else { return };
    let mut hit = None;
    ctx.input_mut(|i| {
        i.events.retain(|e| match e {
            Event::Key { key, pressed, modifiers, repeat, .. } => {
                if *pressed && !*repeat {
                    hit = Some((*key, *modifiers));
                }
                false
            }
            Event::Text(_) => false,
            _ => true,
        });
    });
    let Some((k, m)) = hit else { return };
    if k == Key::Escape {
        app.settings.capture = None;
        app.settings.reject = None;
        return;
    }
    match key_name(k, m) {
        Ok(s) => {
            let c = &mut app.cfg;
            let (mine, other) = if which == 0 { (&mut c.hotkey_clip, &c.hotkey_pause) } else { (&mut c.hotkey_pause, &c.hotkey_clip) };
            if s == *other {
                app.settings.reject = Some(tr("もう一方で使用中", "Already used"));
            } else {
                *mine = s;
                app.settings.capture = None;
                app.settings.reject = None;
            }
        }
        Err(e) => app.settings.reject = Some(e),
    }
}

const ROW: f32 = 46.0;

/// 縦に並ぶ行の置き場所。
struct Col {
    x: f32,
    w: f32,
    y: f32,
}
impl Col {
    /// 見出しと、行をまとめる 1 枚の面
    fn group(&mut self, ui: &mut Ui, title: &str, body: impl FnOnce(&mut Self, &mut Ui)) {
        text(ui, pos2(self.x + 4.0, self.y + 12.0), Align2::LEFT_CENTER, title, 13.0, MUTED);
        self.y += 28.0;
        let bg = ui.painter().add(Shape::Noop);
        let top = self.y;
        body(self, ui);
        let r = Rect::from_min_max(pos2(self.x, top), pos2(self.x + self.w, self.y));
        ui.painter().set(bg, Shape::rect_filled(r, 10, SURFACE));
        self.y += 14.0;
    }
    fn take(&mut self, h: f32) -> Rect {
        let r = Rect::from_min_size(pos2(self.x, self.y), vec2(self.w, h));
        self.y += h;
        r
    }
    /// 名前だけの行。右側は呼ぶ側が置く
    fn row(&mut self, ui: &Ui, label: &str, dim: bool) -> Rect {
        let r = self.take(ROW);
        text(ui, pos2(r.left() + 16.0, r.center().y), Align2::LEFT_CENTER, label, 14.0, if dim { MUTED } else { TEXT });
        r.shrink2(vec2(16.0, 0.0))
    }
    fn switch(&mut self, ui: &mut Ui, label: &str, v: &mut bool) {
        let r = self.row(ui, label, false);
        toggle(ui, Rect::from_center_size(pos2(r.right() - 20.0, r.center().y), vec2(48.0, 38.0)), label, v, label);
    }
    /// 押すと下に開く行。right = 値の右端
    fn fold(&mut self, ui: &mut Ui, st: &mut Option<Open>, me: Open, label: &str, value: &str, dim: bool, inset: f32) -> bool {
        let r = Rect::from_min_size(pos2(self.x, self.y), vec2(self.w, ROW));
        let q = ui.interact(r, ui.make_persistent_id(("row", format!("{me:?}"))), Sense::click());
        q.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{label} {value}")));
        let open = *st == Some(me);
        if q.hovered() || open {
            ui.painter().rect_filled(r.shrink(3.0), R, RAISED);
        }
        self.row(ui, label, dim);
        let x = r.right() - 16.0 - inset;
        if !dim || open || q.hovered() || q.has_focus() {
            draw(ui.painter(), if open { Icon::Up } else { Icon::Down }, pos2(x - 8.0, r.center().y), 14.0, MUTED);
        }
        text(ui, pos2(x - 24.0, r.center().y), Align2::RIGHT_CENTER, value, 13.0, MUTED);
        focus_ring(ui, &q, r.shrink(3.0));
        if q.clicked() {
            *st = if open { None } else { Some(me) };
        }
        q.on_hover_cursor(egui::CursorIcon::PointingHand);
        open
    }
    /// 開いた中身の面
    fn body(&mut self, ui: &Ui, h: f32) -> Rect {
        let r = self.take(h);
        ui.painter().rect_filled(Rect::from_min_max(r.min + vec2(3.0, -11.0), r.max - vec2(3.0, 3.0)), R, RAISED);
        r.shrink2(vec2(16.0, 0.0))
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    while let Ok(p) = app.settings.picked.1.try_recv() {
        app.cfg.save_dir = p;
    }
    let full = ui.max_rect();
    let pad = if full.width() < 640.0 { 12.0 } else { 20.0 };
    let two = full.width() >= 860.0;
    let w = (full.width() - pad * 2.0).min(if two { 1040.0 } else { 600.0 });
    let left = full.left() + ((full.width() - w) / 2.0).floor();
    app.engine.meters.store(false, Ordering::Relaxed);
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        let top = ui.max_rect().top() + 4.0;
        let cw = if two { (w - 20.0) / 2.0 } else { w };
        let mut a = Col { x: left, w: cw, y: top };
        let key = app.cfg.hotkey_clip.clone();
        a.group(ui, &tr(format!("手動キャプチャ ({key})"), format!("Manual capture ({key})")), |c, ui| manual(app, ui, c));
        a.group(ui, tr("自動で保存する場面", "Save automatically when"), |c, ui| events(app, ui, c));
        let mut b = Col { x: if two { left + cw + 20.0 } else { left }, w: cw, y: if two { top } else { a.y } };
        b.group(ui, tr("保存先", "Storage"), |c, ui| storage(app, ui, c));
        b.group(ui, tr("キー", "Keys"), |c, ui| keys(app, ui, c));
        b.group(ui, tr("その他", "Other"), |c, ui| other(app, ui, c));
        ui.allocate_rect(Rect::from_min_size(pos2(left, top), vec2(w, a.y.max(b.y) - top)), Sense::hover());
    });
}

/// 「前後の秒数」か「試合全体」か。r は上端から使う。
fn length(ui: &mut Ui, r: Rect, k: EventKind, e: &mut EventRule, label: &str) {
    let id = format!("ev{k:?}");
    let seg = Rect::from_min_size(r.min, vec2(248.0, 38.0));
    let items = [(None, tr("前後の秒数", "Seconds"), ""), (None, tr("試合全体", "Whole match"), "")];
    if let Some(i) = segmented(ui, seg, &format!("{id}mode"), &items, e.whole_match as usize) {
        e.whole_match = i == 1;
    }
    if e.whole_match {
        return;
    }
    let y = r.top() + 72.0;
    let nw = 86.0;
    let track = Rect::from_min_max(pos2(r.left() + nw + 16.0, y - 16.0), pos2(r.right() - nw - 16.0, y + 16.0));
    range(ui, track, &id, &mut e.pre_s, &mut e.post_s, e.enabled, label);
    let lo = (e.post_s == 0) as u32;
    let q = Rect::from_center_size(pos2(r.left() + nw / 2.0, y), vec2(nw, 30.0));
    number(ui, q, &mut e.pre_s, lo, MAX_PRE_S, tr("秒前", "s before"), tr("何秒前から", "Seconds before"));
    let lo = (e.pre_s == 0) as u32;
    let q = Rect::from_center_size(pos2(r.right() - nw / 2.0, y), vec2(nw, 30.0));
    number(ui, q, &mut e.post_s, lo, MAX_POST_S, tr("秒後", "s after"), tr("何秒後まで", "Seconds after"));
}

/// いちばん使う設定なので、畳まずに見せる。
fn manual(app: &mut App, ui: &mut Ui, c: &mut Col) {
    let k = EventKind::Manual;
    let mut e = app.cfg.rule(k);
    let note = if e.whole_match {
        tr("試合が終わると保存します。試合中でなければ、前後の秒数で残します", "Saved when the match ends. Outside a match, the seconds are used")
    } else {
        tr("キーを押した時点の前後を保存します", "Saves around the moment you press the key")
    };
    let r = c.take(if e.whole_match { 80.0 } else { 136.0 }).shrink2(vec2(16.0, 0.0));
    text(ui, pos2(r.left(), r.bottom() - 16.0), Align2::LEFT_CENTER, elide(ui, note, 12.0, r.width()), 12.0, MUTED);
    length(ui, Rect::from_min_max(r.min + vec2(0.0, 10.0), r.max), k, &mut e, &name(k, 0));
    app.cfg.events.insert(k, e);
}

fn events(app: &mut App, ui: &mut Ui, c: &mut Col) {
    use EventKind as E;
    for k in [E::Knock, E::Kill, E::Knocked, E::Killed, E::KillLeader, E::Champion, E::Placement, E::KillCount, E::Voice, E::FullMatch] {
        let id = format!("ev{k:?}");
        let mut e = app.cfg.rule(k);
        let limit = match k {
            E::Placement => Some((1, 20)),
            E::KillCount => Some((1, 30)),
            _ => None,
        };
        if let Some((lo, hi)) = limit {
            e.threshold = e.threshold.clamp(lo, hi);
        }
        let label = name(k, e.threshold);
        if k == E::FullMatch {
            let r = c.row(ui, &label, !e.enabled);
            toggle(ui, Rect::from_center_size(pos2(r.right() - 20.0, r.center().y), vec2(48.0, 38.0)), (&id, "on"), &mut e.enabled, &label);
            app.cfg.events.insert(k, e);
            continue;
        }
        let y = c.y + ROW / 2.0;
        let value = if e.enabled { span(&e) } else { String::new() };
        // 数字のある行は、数字そのものを一覧で変えられる
        let shown = if limit.is_some() { "" } else { &label };
        let open = c.fold(ui, &mut app.settings.open, Open::Event(k), shown, &value, !e.enabled, 58.0);
        if let Some((lo, hi)) = limit {
            let s = Rect::from_min_size(pos2(c.x + 14.0, y - 14.0), vec2(88.0, 28.0));
            stepper(ui, s, &id, &mut e.threshold, lo, hi, &label);
            let t = if k == E::Placement { tr("位以内", "place or better") } else { tr("キル以上", "kills or more") };
            text(ui, pos2(s.right() + 10.0, y), Align2::LEFT_CENTER, t, 14.0, if e.enabled { TEXT } else { MUTED });
        }
        toggle(ui, Rect::from_center_size(pos2(c.x + c.w - 36.0, y), vec2(48.0, 38.0)), (&id, "on"), &mut e.enabled, &label);
        if open {
            let r = c.body(ui, if e.whole_match { 56.0 } else { 108.0 });
            length(ui, r, k, &mut e, &label);
            if k == E::Voice {
                voice(app, ui, c);
            }
        }
        app.cfg.events.insert(k, e);
    }
}

fn voice(app: &mut App, ui: &mut Ui, col: &mut Col) {
    app.engine.meters.store(true, Ordering::Relaxed);
    let st = app.live.st.clone();
    let on_air = app.live.online == Some(true);
    let c = &mut app.cfg;
    for (n, on, db, now) in [
        (tr("自分", "Me"), &mut c.voice_mic, &mut c.voice_mic_db, st.mic_db),
        ("Discord", &mut c.voice_discord, &mut c.voice_discord_db, st.discord_db),
    ] {
        let r = col.body(ui, 42.0);
        let cy = r.top() + 14.0;
        text(ui, pos2(r.left(), cy), Align2::LEFT_CENTER, n, 13.0, if *on { TEXT } else { MUTED });
        toggle(ui, Rect::from_center_size(pos2(r.right() - 20.0, cy), vec2(48.0, 34.0)), ("vo", n), on, n);
        // 声の大きさがつまみを越えたら保存
        let g = Rect::from_min_max(pos2(r.left() + 90.0, cy - 16.0), pos2(r.right() - 64.0, cy + 16.0));
        let t = |db: f32| ((db + 60.0) / 60.0).clamp(0.0, 1.0);
        if let Some(v) = gauge(ui, g, n, if on_air { t(now) } else { 0.0 }, 0.0, t(*db), 1.0 / 60.0, *on, n) {
            *db = (v * 60.0 - 60.0).round();
        }
    }
}

const GB_MAX: f32 = 2000.0;
/// 容量は対数目盛り。右端は無制限。
fn gb_t(gb: f32) -> f32 {
    if gb <= 0.0 { 0.0 } else { (gb.max(1.0).ln() / GB_MAX.ln() * 0.94).min(0.94) }
}
fn t_gb(t: f32) -> u32 {
    if t > 0.97 {
        return 0;
    }
    let g = (t.min(0.94) / 0.94 * GB_MAX.ln()).exp();
    let step = if g < 20.0 { 1.0 } else if g < 100.0 { 5.0 } else if g < 500.0 { 10.0 } else { 50.0 };
    ((g / step).round() * step).max(1.0) as u32
}

fn storage(app: &mut App, ui: &mut Ui, c: &mut Col) {
    // 行そのものが変更ボタン
    let r = Rect::from_min_size(pos2(c.x, c.y), vec2(c.w, ROW));
    let q = ui.interact(r, ui.make_persistent_id("dir"), Sense::click());
    let path = app.cfg.save_dir.display().to_string();
    q.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{} {path}", tr("フォルダを変更", "Change folder"))));
    if q.hovered() {
        ui.painter().rect_filled(r.shrink(3.0), R, RAISED);
    }
    c.row(ui, tr("フォルダ", "Folder"), false);
    let shown = elide(ui, &path, 13.0, c.w - 130.0);
    text(ui, pos2(r.right() - 16.0, r.center().y), Align2::RIGHT_CENTER, shown, 13.0, MUTED);
    focus_ring(ui, &q, r.shrink(3.0));
    if q.clicked() {
        let tx = app.settings.picked.0.clone();
        let ctx = ui.ctx().clone();
        win::pick_folder(&app.cfg.save_dir, move |p| {
            let _ = tx.send(p);
            ctx.request_repaint();
        });
    }
    q.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(&path);

    let lim = app.cfg.max_gb;
    let v = if lim == 0 { tr("無制限", "Unlimited").into() } else { format!("{lim} GB") };
    if c.fold(ui, &mut app.settings.open, Open::Limit, tr("容量の上限", "Size limit"), &v, false, 0.0) {
        let b = c.body(ui, 76.0);
        let (used, kept) = app.lib.used();
        let (u, k) = (used as f32 / 1e9, kept as f32 / 1e9);
        let g = Rect::from_min_max(pos2(b.left() + 6.0, b.top()), pos2(b.right() - 100.0, b.top() + 32.0));
        let t = if lim == 0 { 1.0 } else { gb_t(lim as f32) };
        // 1 GB 未満でも「使っている」ことが見えるように下限を付ける
        let lv = |x: f32| if x > 0.0 { gb_t(x).max(0.012) } else { 0.0 };
        if let Some(v) = gauge(ui, g, "cap", lv(u), if u > 0.0 { lv(u) * k / u } else { 0.0 }, t, 0.02, true, tr("容量の上限", "Size limit")) {
            let mut n = t_gb(v);
            // キー 1 回で丸めに負けないように
            if n == lim && v != t && lim > 0 {
                n = if v > t { lim + 1 } else { (lim - 1).max(1) };
            }
            app.cfg.max_gb = n;
        }
        let mut m = app.cfg.max_gb;
        ui.place(
            Rect::from_min_size(pos2(b.right() - 84.0, g.center().y - 15.0), vec2(84.0, 30.0)),
            egui::DragValue::new(&mut m)
                .range(0..=9999)
                .speed(0.5)
                .update_while_editing(false)
                .custom_formatter(|v, _| if v < 1.0 { tr("無制限", "Unlimited").into() } else { format!("{v:.0} GB") })
                .custom_parser(|s| if s.contains('無') || s.starts_with(['U', 'u']) { Some(0.0) } else { s.trim().trim_end_matches(['G', 'B', 'g', 'b', ' ']).parse().ok() }),
        );
        app.cfg.max_gb = m;
        text(ui, pos2(b.left(), b.top() + 50.0), Align2::LEFT_CENTER, tr("超えると古い順に消えます (保護したものは残ります)", "Oldest clips are removed first. Protected clips stay."), 12.0, MUTED);
    }

    let r = c.row(ui, tr("画質", "Quality"), false);
    let q = [Quality::Light, Quality::Standard, Quality::High];
    let items = [(None, "720p", ""), (None, "1080p", ""), (None, tr("最高", "Max"), "")];
    let sel = q.iter().position(|x| *x == app.cfg.quality).unwrap_or(1);
    let b = Rect::from_min_max(pos2(r.right() - 270.0, r.top() + 4.0), pos2(r.right(), r.bottom() - 4.0));
    if let Some(i) = segmented(ui, b, "quality", &items, sel) {
        app.cfg.quality = q[i];
    }

    let ex = format!("{}.mp4", library::render_name(&app.cfg.name_template, "2026-12-22", "21-34-05", EventKind::Kill.label(), 4));
    let shown = elide(ui, &ex, 13.0, c.w - 150.0);
    if c.fold(ui, &mut app.settings.open, Open::Name, tr("ファイル名", "File name"), &shown, false, 0.0) {
        let b = c.body(ui, 88.0);
        naming(app, ui, b);
    }
}

fn naming(app: &mut App, ui: &mut Ui, b: Rect) {
    let id = egui::Id::unique("name-tpl");
    let f = Rect::from_min_size(b.min, vec2(b.width(), 36.0));
    ui.painter().rect_filled(f, 6, BG);
    let out = ui
        .scope_builder(egui::UiBuilder::new().max_rect(f), |ui| {
            TextEdit::singleline(&mut app.cfg.name_template)
                .id(id)
                .font(body(14.0))
                .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(12, 8)))
                .desired_width(f.width())
                .char_limit(100)
                .show(ui)
        })
        .inner;
    if out.response.has_focus() {
        focus_ring(ui, &out.response, f);
    }
    // 変数はカーソル位置に入る
    let cur = out.state.cursor.char_range();
    let mut x = b.left();
    for (tok, l) in [("{date}", tr("日付", "Date")), ("{time}", tr("時刻", "Time")), ("{event}", tr("種類", "Event")), ("{kills}", tr("キル数", "Kills"))] {
        let b = Btn { icon: Some(Icon::Plus), label: l, tip: tok, ..Default::default() };
        let w = b.width(ui, 32.0) - 4.0;
        if b.at(ui, Rect::from_min_size(pos2(x, f.bottom() + 8.0), vec2(w, 30.0)), tok).clicked() {
            let s = &mut app.cfg.name_template;
            let n = s.chars().count();
            let (a, b) = cur.map_or((n, n), |r| {
                let q = r.as_sorted_char_range();
                (usize::from(q.start).min(n), usize::from(q.end).min(n))
            });
            // 既存の {変数} の途中には差し込まない
            let c: Vec<char> = s.chars().collect();
            let open = c[..a].iter().rposition(|c| *c == '{').filter(|i| !c[*i..a].contains(&'}'));
            let (a, b) = match open.and_then(|_| c[a..].iter().position(|c| *c == '}')) {
                Some(e) => (a + e + 1, b.max(a + e + 1)),
                None => (a, b),
            };
            *s = s.chars().take(a).chain(tok.chars()).chain(s.chars().skip(b)).collect();
            let mut st = out.state.clone();
            st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(a + tok.chars().count()))));
            st.store(ui.ctx(), id);
            ui.memory_mut(|m| m.request_focus(id));
        }
        x += w + 6.0;
    }
}

fn keys(app: &mut App, ui: &mut Ui, col: &mut Col) {
    for (i, l) in [tr("保存", "Save clip"), tr("自動保存を止める / 再開", "Pause / resume auto save")].into_iter().enumerate() {
        let r = col.row(ui, l, false);
        let on = app.settings.capture == Some(i);
        let b = Rect::from_min_max(pos2(r.right() - 150.0, r.top() + 6.0), pos2(r.right(), r.bottom() - 6.0));
        let resp = ui.interact(b, ui.make_persistent_id(("key", i)), Sense::click());
        let cur = if i == 0 { &app.cfg.hotkey_clip } else { &app.cfg.hotkey_pause };
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{l} {cur}")));
        let taken = !on && app.live.st.hotkey_errors.contains(cur);
        let warn = format!("{cur} {}", tr("使用中", "in use"));
        let (t, fg) = if on {
            match app.settings.reject {
                Some(e) => (e, BAD),
                None => (tr("キーを押す…", "Press a key…"), KEEP),
            }
        } else if taken {
            (&warn[..], BAD)
        } else {
            (&cur[..], TEXT)
        };
        let p = ui.painter();
        p.rect_filled(b, 6, if resp.hovered() || on { HOVER } else { RAISED });
        if on {
            p.rect_stroke(b, 6, Stroke::new(1.5, KEEP), StrokeKind::Inside);
        }
        text(ui, b.center(), Align2::CENTER_CENTER, t, 14.0, fg);
        focus_ring(ui, &resp, b);
        if resp.clicked() {
            app.settings.capture = if on { None } else { Some(i) };
            app.settings.reject = None;
        } else if on && resp.clicked_elsewhere() {
            app.settings.capture = None;
            app.settings.reject = None;
        }
        resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
}

fn other(app: &mut App, ui: &mut Ui, col: &mut Col) {
    let c = &mut app.cfg;
    col.switch(ui, tr("自分の声も録音", "Record my microphone"), &mut c.record_mic);
    col.switch(ui, tr("保存したら音で知らせる", "Play a sound when saved"), &mut c.sound_cue);
    col.switch(ui, tr("Windows と一緒に起動", "Start with Windows"), &mut c.autostart);
    let r = col.row(ui, tr("言語", "Language"), false);
    let l = [Language::Auto, Language::Ja, Language::En];
    let items = [(None, tr("自動", "Auto"), ""), (None, "日本語", ""), (None, "English", "")];
    let b = Rect::from_min_max(pos2(r.right() - 270.0, r.top() + 4.0), pos2(r.right(), r.bottom() - 4.0));
    let sel = l.iter().position(|x| *x == c.language).unwrap_or(0);
    if let Some(i) = segmented(ui, b, "lang", &items, sel) {
        c.language = l[i];
        apexclip::config::set_language(c.language);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hotkeys() {
        let ca = Modifiers { ctrl: true, alt: true, ..Default::default() };
        assert_eq!(key_name(Key::F8, Modifiers::NONE).unwrap(), "F8");
        assert_eq!(key_name(Key::S, ca).unwrap(), "Ctrl+Alt+S");
        assert_eq!(key_name(Key::Num5, ca).unwrap(), "Ctrl+Alt+5");
        assert!(key_name(Key::W, Modifiers::NONE).is_err());
        assert!(key_name(Key::W, Modifiers::SHIFT).is_err());
        assert!(key_name(Key::Space, ca).is_err());
    }
    #[test]
    fn capacity_scale() {
        for g in [1, 5, 10, 20, 50, 100, 250, 500, 1000] {
            assert_eq!(t_gb(gb_t(g as f32)), g);
        }
        assert_eq!(t_gb(1.0), 0);
    }
}
