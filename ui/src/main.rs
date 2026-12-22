//! 設定とクリップ一覧の画面。エンジン (apexclip.exe) とは別プロセスで、閉じている間は何も消費しない。
#![windows_subsystem = "windows"]

mod clips;
mod dev;
mod engine;
mod icons;
mod mini;
mod settings;
mod theme;
mod widgets;
mod win;

use apexclip::config::{data_dir, set_language, tr, Config};
use apexclip::ipc::{Request, State, Status};
use eframe::egui::{
    self, pos2, vec2, Align2, CentralPanel, Color32, Context, Frame, Rect, Ui, ViewportBuilder, ViewportCommand, WindowLevel,
};
use icons::{draw, Icon};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use theme::*;
use widgets::*;

pub const MAIN: [f32; 2] = [1060.0, 760.0];
const MIN: [f32; 2] = [480.0, 420.0];

/// ウィンドウの置き場所。
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct WinState {
    main: Option<[f32; 2]>,
    size: [f32; 2],
    maximized: bool,
    mini_at: Option<[f32; 2]>,
    mini: bool,
    pin: bool,
    settings: bool,
}
impl Default for WinState {
    fn default() -> Self {
        Self { main: None, size: MAIN, maximized: false, mini_at: None, mini: false, pin: true, settings: false }
    }
}
impl WinState {
    fn path() -> std::path::PathBuf {
        data_dir().join("ui.json")
    }
    fn load() -> Self {
        std::fs::read(Self::path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn save(&self) {
        let _ = std::fs::create_dir_all(data_dir());
        let _ = std::fs::write(Self::path(), serde_json::to_vec(self).unwrap_or_default());
    }
}

#[derive(Default)]
pub struct Live {
    /// None = 確認中
    pub online: Option<bool>,
    pub st: Status,
}

pub struct Look1 {
    icon: Icon,
    text: &'static str,
    color: Color32,
}

pub struct App {
    cfg: Config,
    /// 最後にディスクと一致していた内容
    on_disk: Config,
    save_at: Option<Instant>,
    engine: engine::Engine,
    lib: engine::Library,
    thumbs: engine::Thumbs,
    live: Live,
    win: WinState,
    win_saved: WinState,
    clips: clips::State,
    settings: settings::State,
    launched: Option<Instant>,
    /// 直近の保存完了を知らせる期限
    saved_until: Option<Instant>,
    toast: Option<(Instant, bool, String)>,
    focused: bool,
    tinted: bool,
    cfg_time: Option<SystemTime>,
    shot: Option<dev::Shot>,
}

fn cfg_mtime() -> Option<SystemTime> {
    std::fs::metadata(Config::path()).ok()?.modified().ok()
}

impl App {
    fn new(ctx: &Context, win: WinState, shot: Option<dev::Shot>) -> Self {
        theme::apply(ctx);
        let cfg = Config::load();
        set_language(cfg.language);
        let lib = engine::Library::start(ctx.clone());
        lib.refresh(&cfg.save_dir);
        Self {
            on_disk: cfg.clone(),
            cfg,
            save_at: None,
            engine: engine::Engine::start(ctx.clone()),
            lib,
            thumbs: engine::Thumbs::start(ctx.clone()),
            live: Live::default(),
            win_saved: win.clone(),
            win,
            clips: Default::default(),
            settings: Default::default(),
            launched: None,
            saved_until: None,
            toast: None,
            focused: true,
            tinted: false,
            cfg_time: cfg_mtime(),
            shot,
        }
    }

    pub fn toast(&mut self, ok: bool, s: &str) {
        self.toast = Some((Instant::now() + Duration::from_secs(4), ok, s.into()));
    }

    fn sync(&mut self, ctx: &Context) {
        self.lib.poll();
        match self.engine.link() {
            None => {}
            Some(Err(())) => self.live = Live { online: Some(false), st: Status::default() },
            Some(Ok(st)) => {
                let was = self.live.online == Some(true);
                if was && st.saved_count > self.live.st.saved_count {
                    self.saved_until = Some(Instant::now() + Duration::from_millis(2500));
                    ctx.request_repaint_after(Duration::from_millis(2550));
                }
                if !was || st.saved_count != self.live.st.saved_count {
                    self.lib.refresh(&self.cfg.save_dir);
                }
                self.launched = None;
                self.live = Live { online: Some(true), st };
            }
        }
        // 戻ってきたときに、外で変わったものを取り込む
        let f = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        if f && !self.focused {
            self.lib.refresh(&self.cfg.save_dir);
            let t = cfg_mtime();
            if self.cfg == self.on_disk && t != self.cfg_time {
                self.cfg = Config::load();
                set_language(self.cfg.language);
                self.on_disk = self.cfg.clone();
                self.cfg_time = t;
            }
        }
        if !f {
            self.settings.capture = None;
        }
        self.focused = f;
    }

    fn autosave(&mut self, ctx: &Context, before: &Config, now: bool) {
        if self.cfg != *before {
            self.save_at = Some(Instant::now() + Duration::from_millis(300));
            ctx.request_repaint_after(Duration::from_millis(310));
        }
        if self.save_at.is_some_and(|t| now || Instant::now() >= t) {
            self.save_at = None;
            if self.cfg == self.on_disk {
                return;
            }
            let moved = self.cfg.save_dir != self.on_disk.save_dir;
            match self.cfg.save() {
                Ok(()) => {
                    self.on_disk = self.cfg.clone();
                    self.cfg_time = cfg_mtime();
                    if now {
                        // 終了時: 裏のスレッドを待たずに直接伝える
                        let _ = apexclip::ipc::send(&Request::Reload);
                    } else {
                        self.engine.send(Request::Reload);
                    }
                }
                Err(_) => self.toast(false, tr("設定を保存できません", "Could not save settings")),
            }
            if moved {
                self.lib.refresh(&self.cfg.save_dir);
            }
        }
    }

    pub fn look(&self) -> Look1 {
        let (icon, text, color) = match (self.live.online, self.live.st.state) {
            (None, _) => (Icon::Wait, tr("確認中", "Checking"), MUTED),
            (Some(false), _) => (Icon::Power, tr("停止中", "Stopped"), MUTED),
            (_, State::Waiting) => (Icon::Wait, tr("Apex 待ち", "Waiting for Apex"), MUTED),
            (_, State::Ready | State::InMatch) => (Icon::Rec, tr("録画中", "Recording"), REC),
            (_, State::Paused) => (Icon::Pause, tr("自動保存 停止中", "Auto save paused"), MUTED),
            (_, State::Error) => (Icon::Warn, tr("エラー", "Error"), BAD),
        };
        Look1 { icon, text, color }
    }

    pub fn save_button(&mut self, ui: &mut Ui, r: Rect, key: bool) {
        let done = self.saved_until.is_some_and(|t| Instant::now() < t);
        let save = tr("保存", "Save");
        let label = if done { tr("保存しました", "Saved") } else if self.live.st.saving { tr("保存中", "Saving") } else { save };
        let enabled = self.live.online == Some(true) && self.live.st.buffer_s >= 1.0;
        let k = self.cfg.hotkey_clip.clone();
        let b = Btn { label, key: if key && label == save { &k } else { "" }, tip: tr("いまの場面を保存", "Save the last moments"), look: Look::Primary, enabled, ..Default::default() };
        if b.at(ui, r, "save").clicked() {
            self.engine.send(Request::Clip);
        }
    }

    pub fn pause_button(&mut self, ui: &mut Ui, r: Rect) {
        let paused = self.live.st.state == State::Paused;
        let tip = if paused { tr("自動保存を再開", "Resume auto save") } else { tr("自動保存を止める", "Pause auto save") };
        let icon = if paused { Icon::Play } else { Icon::Pause };
        if (Btn { icon: Some(icon), tip, look: Look::Ghost, enabled: self.live.online == Some(true), ..Default::default() }).at(ui, r, "pause").clicked() {
            self.engine.send(Request::TogglePause);
        }
    }

    pub fn launch_button(&mut self, ui: &mut Ui, r: Rect) {
        let busy = self.launched.is_some_and(|t| t.elapsed() < Duration::from_secs(6));
        let label = if busy { tr("起動しています", "Starting") } else { tr("録画を開始", "Start recording") };
        let b = Btn { label, look: Look::Primary, enabled: !busy, ..Default::default() };
        if b.at(ui, r, "launch").clicked() {
            if win::shot() || engine::launch() {
                self.launched = Some(Instant::now());
                ui.ctx().request_repaint_after(Duration::from_millis(6100));
            } else {
                self.toast(false, tr("apexclip.exe が見つかりません", "apexclip.exe not found"));
            }
        }
    }

    pub fn apply_level(&self, ctx: &Context) {
        let top = self.win.mini && self.win.pin;
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(if top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal }));
    }

    pub fn set_mini(&mut self, ctx: &Context, on: bool) {
        self.settings.capture = None;
        self.win.mini = on;
        let cmd = |c| ctx.send_viewport_cmd(c);
        if on {
            self.thumbs.clear();
            cmd(ViewportCommand::Maximized(false));
        }
        cmd(ViewportCommand::Decorations(!on));
        cmd(ViewportCommand::MinInnerSize(if on { mini::SIZE.into() } else { MIN.into() }));
        cmd(ViewportCommand::InnerSize(if on { mini::SIZE.into() } else { self.win.size.into() }));
        cmd(ViewportCommand::Resizable(!on));
        if let Some(p) = if on { self.win.mini_at } else { self.win.main } {
            cmd(ViewportCommand::OuterPosition(p.into()));
        }
        if !on && self.win.maximized {
            cmd(ViewportCommand::Maximized(true));
        }
        self.apply_level(ctx);
    }

    /// 位置と大きさを覚える。モード切替の途中の値は大きさで見分けて捨てる。
    fn track_window(&mut self, ctx: &Context) {
        if self.shot.is_some() {
            return;
        }
        let v = ctx.input(|i| i.viewport().clone());
        let (Some(o), Some(i), Some(false)) = (v.outer_rect, v.inner_rect, v.minimized) else { return };
        let max = v.maximized == Some(true);
        let is_mini = (i.width() - mini::SIZE[0]).abs() < 3.0 && (i.height() - mini::SIZE[1]).abs() < 3.0;
        if self.win.mini && is_mini {
            self.win.mini_at = Some([o.left(), o.top()]);
        } else if !self.win.mini && !is_mini && i.width() >= MIN[0] - 3.0 {
            self.win.maximized = max;
            if !max {
                self.win.main = Some([o.left(), o.top()]);
                self.win.size = [i.width(), i.height()];
            }
        }
    }

    fn top_bar(&mut self, ui: &mut Ui, r: Rect) {
        let wide = r.width() >= 760.0;
        let pad = if r.width() < 640.0 { 12.0 } else { 20.0 };
        let cy = r.center().y;
        let h = 38.0;
        let items: &[(Option<Icon>, &str, &str)] = &[(None, tr("クリップ", "Clips"), ""), (None, tr("設定", "Settings"), "")];
        let tabs = Rect::from_min_size(pos2(r.left() + pad, cy - h / 2.0), vec2(if wide { 224.0 } else { 168.0 }, h));
        if let Some(i) = segmented(ui, tabs, "tabs", items, self.win.settings as usize) {
            self.win.settings = i == 1;
            self.settings.capture = None;
        }

        let mut x = r.right() - pad;
        let mut slot = |w: f32, gap: f32| {
            x -= w;
            let s = Rect::from_min_size(pos2(x, cy - h / 2.0), vec2(w, h));
            x -= gap;
            s
        };
        if (Btn { icon: Some(Icon::Mini), tip: tr("ミニ表示", "Mini panel"), look: Look::Ghost, ..Default::default() }).at(ui, slot(h, 8.0), "mini").clicked() {
            self.set_mini(ui.ctx(), true);
        }
        let offline = self.live.online == Some(false);
        if offline {
            self.launch_button(ui, slot(168.0, 16.0));
        } else {
            let kw = width(ui, &self.cfg.hotkey_clip, body(12.0)) + 22.0;
            self.save_button(ui, slot(if wide { 84.0 + kw } else { 72.0 }, 8.0), wide);
            self.pause_button(ui, slot(h, 12.0));
        }
        // 状態。狭いときは印だけ
        let v = self.look();
        let tw = width(ui, v.text, body(14.0));
        let show_text = x - tabs.right() - 12.0 >= 26.0 + tw;
        let lx = x - if show_text { 26.0 + tw } else { 20.0 };
        let q = Rect::from_min_max(pos2(lx, cy - 16.0), pos2(x, cy + 16.0));
        if v.icon == Icon::Rec {
            ui.painter().circle_filled(pos2(lx + 10.0, cy), 5.0, v.color);
        } else {
            draw(ui.painter(), v.icon, pos2(lx + 10.0, cy), 17.0, v.color);
        }
        if show_text {
            text(ui, pos2(lx + 26.0, cy), Align2::LEFT_CENTER, v.text, 14.0, TEXT);
        }
        ui.interact(q, ui.make_persistent_id("state"), egui::Sense::hover()).on_hover_text(v.text);
    }

    fn main_view(&mut self, ui: &mut Ui) {
        let full = ui.max_rect();
        let bar = Rect::from_min_size(full.min, vec2(full.width(), 64.0));
        self.top_bar(ui, bar);
        let mut y = bar.bottom();
        if self.live.online == Some(true) && self.live.st.state == State::Error {
            let e = Rect::from_min_size(pos2(full.left(), y), vec2(full.width(), 34.0));
            ui.painter().rect_filled(e, 0, Color32::from_rgb(0x4A, 0x25, 0x22));
            draw(ui.painter(), Icon::Warn, pos2(e.left() + 30.0, e.center().y), 18.0, BAD);
            let m = elide(ui, &self.live.st.message, 14.0, e.width() - 70.0);
            text(ui, pos2(e.left() + 50.0, e.center().y), Align2::LEFT_CENTER, m, 14.0, TEXT);
            y = e.bottom();
        }
        let body = Rect::from_min_max(pos2(full.left(), y + 1.0), full.max);
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            ui.set_clip_rect(body);
            if self.win.settings {
                settings::show(self, ui)
            } else {
                clips::show(self, ui)
            }
        });
    }

    fn draw_toast(&mut self, ui: &mut Ui) {
        let Some((t, ok, s)) = &self.toast else { return };
        let now = Instant::now();
        if now >= *t {
            self.toast = None;
            return;
        }
        ui.ctx().request_repaint_after(*t - now);
        let r = ui.max_rect();
        let s = elide(ui, s, 14.0, r.width() - 80.0);
        let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("toast")));
        let q = Rect::from_center_size(pos2(r.center().x, r.bottom() - 34.0), vec2(width(ui, &s, body(14.0)) + 56.0, 40.0));
        p.rect_filled(q, 10, TEXT);
        draw(&p, if *ok { Icon::Check } else { Icon::Warn }, pos2(q.left() + 24.0, q.center().y), 18.0, INK);
        p.text(pos2(q.left() + 40.0, q.center().y), Align2::LEFT_CENTER, s, body(14.0), INK);
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &Context, raw: &mut egui::RawInput) {
        if let Some(s) = &mut self.shot {
            s.input(ctx, raw);
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.sync(&ctx);
        if !self.tinted && win::hwnd().is_some() {
            win::tint_caption(BG);
            self.tinted = true;
        }
        win::set_no_activate(self.win.mini);
        self.track_window(&ctx);
        let before = self.cfg.clone();
        settings::capture_keys(self, &ctx);
        CentralPanel::default().frame(Frame::NONE.fill(BG)).show(ui, |ui| {
            if self.win.mini {
                self.engine.meters.store(false, std::sync::atomic::Ordering::Relaxed);
                mini::show(self, ui)
            } else {
                if !self.win.settings {
                    self.engine.meters.store(false, std::sync::atomic::Ordering::Relaxed);
                }
                self.main_view(ui)
            }
            self.draw_toast(ui);
        });
        self.autosave(&ctx, &before, false);
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.autosave(&Context::default(), &self.cfg.clone(), true);
        if self.win != self.win_saved && self.shot.is_none() {
            self.win.save();
        }
    }

    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        BG.to_normalized_gamma_f32()
    }
}

fn icon() -> Option<egui::IconData> {
    let mut r = png::Decoder::new(std::io::Cursor::new(include_bytes!("../assets/icon.png"))).read_info().ok()?;
    let mut rgba = vec![0; r.output_buffer_size()?];
    let i = r.next_frame(&mut rgba).ok()?;
    Some(egui::IconData { rgba, width: i.width, height: i.height })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let shot = dev::Shot::parse(&args);
    if shot.is_some() && std::env::var_os("APEXCLIP_DATA").is_none() {
        // 本物の設定を触らない
        std::process::exit(2);
    }
    let mut w = if shot.is_some() { WinState::default() } else { WinState::load() };
    if let Some(s) = &shot {
        w.mini = s.view == "mini";
        w.settings = s.view == "settings";
        win::SHOT.store(true, std::sync::atomic::Ordering::Relaxed);
    } else if win::focus_existing() {
        return;
    }
    if args.iter().any(|a| a == "--mini") {
        w.mini = true;
    }

    let mut size = if w.mini { mini::SIZE } else { w.size };
    let mut v = ViewportBuilder::default().with_title(win::TITLE).with_min_inner_size(if w.mini { mini::SIZE } else { MIN });
    if let Some(s) = &shot {
        size = s.size.map(|x| x * s.scale);
        v = v.with_visible(false).with_active(false).with_min_inner_size([10.0, 10.0]);
    }
    v = v.with_inner_size(size).with_decorations(!w.mini).with_resizable(!w.mini).with_maximized(w.maximized && !w.mini);
    if w.mini && w.pin && shot.is_none() {
        v = v.with_always_on_top();
    }
    let at = if w.mini { w.mini_at } else { w.main };
    let placed = at.filter(|p| win::on_screen(p[0], p[1], size[0], size[1]));
    if let Some(p) = placed {
        v = v.with_position(p);
    }
    if let Some(i) = icon() {
        v = v.with_icon(Arc::new(i));
    }
    let opt = eframe::NativeOptions { viewport: v, centered: placed.is_none(), ..Default::default() };
    let r = eframe::run_native(
        win::TITLE,
        opt,
        Box::new(move |cc| {
            if let Some(s) = &shot {
                cc.egui_ctx.set_zoom_factor(s.scale);
            }
            Ok(Box::new(App::new(&cc.egui_ctx, w, shot)))
        }),
    );
    if r.is_err() {
        std::process::exit(1);
    }
}
