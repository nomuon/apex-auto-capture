//! ウルトラワイドの余白に置く小さなパネル。どこでもつかんで動かせる。
use crate::icons::{draw, Icon};
use crate::theme::*;
use crate::widgets::*;
use crate::{win, App};
use apexclip::config::tr;
use eframe::egui::{pos2, vec2, Align2, Rect, Sense, Stroke, StrokeKind, Ui, ViewportCommand};

pub const SIZE: [f32; 2] = [264.0, 104.0];

pub fn show(app: &mut App, ui: &mut Ui) {
    let r = ui.max_rect();
    let bg = ui.interact(r, ui.make_persistent_id("mini-bg"), Sense::click_and_drag() - Sense::FOCUSABLE);
    if bg.drag_started() || bg.dragged() {
        win::drag_window(bg.drag_started());
    }
    if bg.double_clicked() {
        app.set_mini(ui.ctx(), false);
    }
    let v = app.look();
    ui.painter().rect_stroke(r, 0, Stroke::new(1.0, LINE), StrokeKind::Inside);
    let y = r.top() + 22.0;
    if v.icon == Icon::Rec {
        ui.painter().circle_filled(pos2(r.left() + 20.0, y), 5.0, v.color);
    } else {
        draw(ui.painter(), v.icon, pos2(r.left() + 20.0, y), 16.0, v.color);
    }
    text(ui, pos2(r.left() + 34.0, y), Align2::LEFT_CENTER, v.text, 14.0, TEXT);
    let mut b = Rect::from_center_size(pos2(r.right() - 20.0, y), vec2(28.0, 28.0));
    if (Btn { icon: Some(Icon::Close), tip: tr("閉じる", "Close"), look: Look::Ghost, ..Default::default() }).at(ui, b, "close").clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Close);
    }
    b = b.translate(vec2(-30.0, 0.0));
    if (Btn { icon: Some(Icon::Expand), tip: tr("大きく", "Expand"), look: Look::Ghost, ..Default::default() }).at(ui, b, "expand").clicked() {
        app.set_mini(ui.ctx(), false);
    }
    b = b.translate(vec2(-30.0, 0.0));
    let pin = app.win.pin;
    let tip = if pin { tr("常に手前: ON", "Always on top: on") } else { tr("常に手前: OFF", "Always on top: off") };
    if (Btn { icon: Some(Icon::Pin), tip, look: if pin { Look::Plain } else { Look::Ghost }, on: pin, ..Default::default() }).at(ui, b, "pin").clicked() {
        app.win.pin = !pin;
        app.apply_level(ui.ctx());
    }

    let b = Rect::from_min_max(pos2(r.left() + 12.0, r.bottom() - 56.0), pos2(r.right() - 12.0, r.bottom() - 12.0));
    if app.live.online == Some(false) {
        app.launch_button(ui, b);
        return;
    }
    let pw = 44.0;
    app.save_button(ui, Rect::from_min_max(b.min, b.max - vec2(pw + 8.0, 0.0)), true);
    app.pause_button(ui, Rect::from_min_max(pos2(b.right() - pw, b.top()), b.max));
}
