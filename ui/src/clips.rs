//! クリップ一覧。見えている行だけ描く。
use crate::icons::{draw, Icon};
use crate::theme::*;
use crate::widgets::*;
use crate::{win, App};
use apexclip::config::{tr, EventKind};
use apexclip::library::{self, Clip};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Key, Rect, ScrollArea, Sense, Stroke, StrokeKind,
    Ui, WidgetInfo, Role,
};
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Default)]
pub struct State {
    only_kept: bool,
    only: Option<EventKind>,
    /// 削除を確認中のクリップ
    confirm: Option<PathBuf>,
}

const GAP: f32 = 14.0;
const FOOT: f32 = 44.0;

fn when(t: SystemTime) -> String {
    let (d, h, m, _) = win::local(t);
    let (today, ..) = win::local(SystemTime::now());
    let day = match today - d {
        0 => tr("今日", "Today").into(),
        1 => tr("昨日", "Yesterday").into(),
        _ => {
            let (y, mo, da) = win::civil(d);
            if y == win::civil(today).0 { format!("{mo}/{da}") } else { format!("{y}/{mo}/{da}") }
        }
    };
    format!("{day} {h}:{m:02}")
}

enum Act {
    Keep(PathBuf, bool),
    Delete(PathBuf),
}

pub fn show(app: &mut App, ui: &mut Ui) {
    if ui.input(|i| i.key_pressed(Key::Escape)) {
        app.clips.confirm = None;
    }
    let full = ui.max_rect();
    let pad = if full.width() < 640.0 { 12.0 } else { 20.0 };
    bar(app, ui, Rect::from_min_size(full.min + vec2(pad, 12.0), vec2(full.width() - pad * 2.0, 36.0)));

    let area = Rect::from_min_max(full.min + vec2(0.0, 58.0), full.max);
    let list: Vec<usize> = (0..app.lib.clips.len())
        .filter(|&i| {
            let c = &app.lib.clips[i];
            (!app.clips.only_kept || c.protected) && app.clips.only.is_none_or(|k| c.meta.events.contains(&k))
        })
        .collect();
    if list.is_empty() {
        if app.lib.loaded {
            empty(app, ui, area);
        }
        return;
    }

    let w = area.width() - pad * 2.0;
    let cols = (((w + GAP) / (236.0 + GAP)).floor() as usize).max(1);
    let cw = ((w - GAP * (cols - 1) as f32) / cols as f32).floor();
    let th = (cw * 9.0 / 16.0).round();
    let row_h = th + FOOT + GAP;
    let rows = list.len().div_ceil(cols);
    let mut act = None;
    app.thumbs.begin(ui.ctx());
    ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
        ScrollArea::vertical().auto_shrink(false).show_viewport(ui, |ui, view| {
            ui.set_height(rows as f32 * row_h + 12.0);
            let top = ui.max_rect().top();
            let a = (view.top() / row_h).floor().max(0.0) as usize;
            // 1 行余分に描き、Tab で画面外の行へ進めるようにする
            let b = ((view.bottom() / row_h).ceil() as usize + 1).min(rows);
            for row in a..b {
                for col in 0..cols {
                    let Some(&i) = list.get(row * cols + col) else { break };
                    let r = Rect::from_min_size(
                        pos2(area.left() + pad + col as f32 * (cw + GAP), top + 4.0 + row as f32 * row_h),
                        vec2(cw, th + FOOT),
                    );
                    if let Some(x) = card(app, ui, i, r, th) {
                        act = Some(x);
                    }
                }
            }
        });
    });
    app.thumbs.end();
    match act {
        Some(Act::Keep(p, on)) => match library::set_protected(&p, on) {
            Ok(()) => {
                if let Some(c) = app.lib.clips.iter_mut().find(|c| c.path == p) {
                    c.protected = on;
                }
            }
            Err(_) => app.toast(false, tr("保護を変更できません", "Could not change protection")),
        },
        Some(Act::Delete(p)) => {
            app.clips.confirm = None;
            match library::delete(&p) {
                Ok(()) => app.lib.clips.retain(|c| c.path != p),
                Err(_) => app.toast(false, tr("削除できません", "Could not delete")),
            }
            app.lib.refresh(&app.cfg.save_dir);
        }
        None => {}
    }
}

fn bar(app: &mut App, ui: &mut Ui, r: Rect) {
    // 右: 使用量。押すとフォルダが開く
    let (used, _) = app.lib.used();
    let limit = app.cfg.max_gb;
    let t = if limit == 0 { bytes(used) } else { format!("{} / {limit} GB", bytes(used)) };
    let b = Btn { icon: Some(Icon::Folder), label: &t, tip: tr("フォルダを開く", "Open folder"), look: Look::Ghost, ..Default::default() };
    let w = b.width(ui, 34.0);
    let f = Rect::from_min_size(pos2(r.right() - w, r.top()), vec2(w, 34.0));
    if b.at(ui, f, "open-dir").clicked() {
        let _ = std::fs::create_dir_all(&app.cfg.save_dir);
        win::open(&app.cfg.save_dir);
    }
    if app.lib.clips.is_empty() {
        return;
    }
    // 左: 絞り込みは 1 つのメニューにまとめる
    let kinds: Vec<EventKind> =
        EventKind::ALL.into_iter().filter(|k| app.lib.clips.iter().any(|c| c.meta.events.contains(k))).collect();
    let st = &mut app.clips;
    let now = if st.only_kept { tr("保護中", "Protected") } else { st.only.map_or(tr("すべて", "All"), |k| k.label()) };
    let b = Btn { icon: Some(Icon::Down), label: now, tip: tr("絞り込み", "Filter"), ..Default::default() };
    let w = b.width(ui, 34.0);
    let q = b.at(ui, Rect::from_min_size(r.min, vec2(w, 34.0)), "filter");
    egui::Popup::menu(&q).show(|ui| {
        ui.set_min_width(150.0);
        if ui.selectable_label(!st.only_kept && st.only.is_none(), tr("すべて", "All")).clicked() {
            (st.only_kept, st.only) = (false, None);
        }
        if ui.selectable_label(st.only_kept, tr("保護中", "Protected")).clicked() {
            (st.only_kept, st.only) = (true, None);
        }
        ui.separator();
        for k in kinds {
            if ui.selectable_label(st.only == Some(k), k.label()).clicked() {
                (st.only_kept, st.only) = (false, Some(k));
            }
        }
    });
}

fn card(app: &mut App, ui: &mut Ui, i: usize, r: Rect, th: f32) -> Option<Act> {
    let c: Clip = app.lib.clips[i].clone();
    let mut act = None;
    let top = Rect::from_min_size(r.min, vec2(r.width(), th));
    let foot = Rect::from_min_max(pos2(r.left(), top.bottom()), r.max);
    let id = ui.make_persistent_id(("clip", &c.path));
    let open = ui.interact(top, id, Sense::click());
    let name = c.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    open.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{} {name}", tr("再生", "Play"))));
    if open.clicked() {
        win::open(&c.path);
    }
    if open.gained_focus() {
        open.scroll_to_me(None);
    }
    let round = CornerRadius { nw: 10, ne: 10, sw: 0, se: 0 };
    let p = ui.painter().clone();
    p.rect_filled(r, 10, SURFACE);
    match app.thumbs.get(&c) {
        Some(t) => {
            // 16:9 に切り抜く (ウルトラワイドの録画でも歪ませない)
            let s = t.resolution_vec2();
            let (sx, sy) = ((s.y * 16.0 / 9.0 / s.x).min(1.0), (s.x * 9.0 / 16.0 / s.y).min(1.0));
            let uv = Rect::from_center_size(pos2(0.5, 0.5), vec2(sx, sy));
            p.add(egui::epaint::RectShape::filled(top, round, Color32::WHITE).with_texture(t.id(), uv));
        }
        None => {
            p.rect_filled(top, round, RAISED);
            draw(&p, Icon::Play, top.center(), 32.0, EDGE);
        }
    }
    let hot = open.hovered() || open.has_focus();
    if hot {
        p.rect_filled(top, round, Color32::from_black_alpha(70));
        p.circle_filled(top.center(), 24.0, TEXT);
        draw(&p, Icon::Play, top.center() + vec2(1.0, 0.0), 22.0, INK);
    }
    // 長さ
    let d = clock(c.meta.duration_s);
    let dw = width(ui, &d, bold(13.0)) + 12.0;
    let dr = Rect::from_min_size(top.right_bottom() - vec2(dw + 8.0, 28.0), vec2(dw, 20.0));
    p.rect_filled(dr, 5, Color32::from_black_alpha(205));
    text_b(ui, dr.center(), Align2::CENTER_CENTER, d, 13.0, TEXT);
    if open.has_focus() {
        p.rect_stroke(top.shrink(2.0), 9, Stroke::new(2.0, FOCUS), StrokeKind::Inside);
    }
    let all = c.meta.events.iter().map(|e| e.label()).collect::<Vec<_>>().join(" / ");
    let more = format!("{}\n{all}\n{}{}  {}\n{name}", tr("フォルダで見る", "Show in folder"), c.meta.kills, tr("キル", " kills"), bytes(c.size));
    let open = open.on_hover_cursor(CursorIcon::PointingHand);

    let inner = foot.shrink2(vec2(12.0, 0.0));
    if app.clips.confirm.as_ref() == Some(&c.path) {
        let y = foot.center().y - 17.0;
        let half = (inner.width() - 8.0) / 2.0;
        // ゴミ箱の真下に「戻す」を置く。勢いで 2 度押しても消えない
        let b = Rect::from_min_size(pos2(inner.left(), y), vec2(half, 34.0));
        let a = b.translate(vec2(half + 8.0, 0.0));
        if (Btn { label: tr("戻す", "Cancel"), ..Default::default() }).at(ui, a, (id, "no")).clicked() {
            app.clips.confirm = None;
        }
        if (Btn { icon: Some(Icon::Trash), label: tr("削除", "Delete"), look: Look::Danger, ..Default::default() }).at(ui, b, (id, "yes")).clicked() {
            act = Some(Act::Delete(c.path.clone()));
        }
        return act;
    }

    let y = foot.center().y;
    // 操作は触れたときだけ。保護中の鍵は常に見せる
    let over = ui.rect_contains_pointer(r) || [("lock"), ("dir"), ("del")].iter().any(|k| ui.memory(|m| m.has_focus(ui.make_persistent_id((id, *k)))));
    let mut end = inner.right();
    if over || open.has_focus() {
        for (k, icon, tip, enabled) in [
            ("del", Icon::Trash, if c.protected { tr("保護中は削除できません", "Protected") } else { tr("削除", "Delete") }, !c.protected),
            ("dir", Icon::Folder, &more[..], true),
            ("lock", if c.protected { Icon::Lock } else { Icon::Unlock }, if c.protected { tr("保護を外す", "Unprotect") } else { tr("保護 (自動で消さない)", "Protect (never auto-delete)") }, true),
        ] {
            let b = Rect::from_center_size(pos2(end - 13.0, y), vec2(32.0, 32.0));
            end -= 34.0;
            let q = Btn { icon: Some(icon), tip, look: Look::Ghost, enabled, on: c.protected && k == "lock", ..Default::default() }.at(ui, b, (id, k));
            if q.clicked() {
                match k {
                    "del" => app.clips.confirm = Some(c.path.clone()),
                    "dir" => win::reveal(&c.path),
                    _ => act = Some(Act::Keep(c.path.clone(), !c.protected)),
                }
            }
        }
    } else if c.protected {
        draw(&p, Icon::Lock, pos2(end - 8.0, y), 16.0, KEEP);
        end -= 26.0;
    }
    // 種類と日時
    let what = c.meta.events.first().map_or(tr("クリップ", "Clip"), |e| e.label());
    let q = text_b(ui, pos2(inner.left(), y), Align2::LEFT_CENTER, what, 14.0, TEXT);
    let t = when(c.created);
    if q.right() + 10.0 + width(ui, &t, body(13.0)) < end - 4.0 {
        text(ui, pos2(q.right() + 10.0, y), Align2::LEFT_CENTER, t, 13.0, MUTED);
    }
    act
}

fn empty(app: &App, ui: &mut Ui, area: Rect) {
    let c = area.center() - vec2(0.0, 30.0);
    let p = ui.painter();
    if !app.lib.clips.is_empty() {
        draw(p, if app.clips.only_kept { Icon::Lock } else { Icon::Clips }, c - vec2(0.0, 20.0), 40.0, EDGE);
        text(ui, c + vec2(0.0, 26.0), Align2::CENTER_CENTER, tr("該当なし", "Nothing here"), 15.0, MUTED);
        return;
    }
    text_b(ui, c, Align2::CENTER_CENTER, tr("まだクリップがありません", "No clips yet"), 17.0, TEXT);
    if app.live.online != Some(true) {
        return;
    }
    let k = &app.cfg.hotkey_clip;
    let kw = width(ui, k, bold(14.0)) + 18.0;
    let t = tr("ですぐ保存", "saves instantly");
    let tw = width(ui, t, body(14.0));
    let x = c.x - (kw + 8.0 + tw) / 2.0;
    let kr = Rect::from_min_size(pos2(x, c.y + 24.0), vec2(kw, 28.0));
    ui.painter().rect_stroke(kr, 6, Stroke::new(1.5, EDGE), StrokeKind::Inside);
    text_b(ui, kr.center(), Align2::CENTER_CENTER, k, 14.0, TEXT);
    text(ui, pos2(kr.right() + 8.0, kr.center().y), Align2::LEFT_CENTER, t, 14.0, MUTED);
}
