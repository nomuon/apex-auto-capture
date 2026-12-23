//! 録画・検出・保存をつなぐ中枢。1 本のスレッドが Recorder を所有する。
use crate::audio::{Audio, Options};
use crate::config::{set_language, tr, Config, EventKind};
use crate::detect::{Detector, Event, Timed};
use crate::ipc::{State, Status};
use crate::log;
use crate::mp4::{Packet, Ticks, TICKS};
use crate::recorder::Recorder;
use crate::video::{Capture, GpuScreen, Out};
use anyhow::Result;
use std::path::PathBuf;
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

pub enum Msg {
    Video(u32, Out),
    Audio(u32, Packet),
    Detected(u32, Vec<Timed>, u32, bool),
    /// 検出器の準備ができたか (できなければ理由)
    Detector(Option<String>),
    Clip,
    TogglePause,
    Reload,
    Quit,
}

/// UI スレッド (トレイ・音) への通知。
pub enum Notice {
    /// 状態と、録画が動いているか
    State(State, bool),
    Saved,
    /// 手動の「試合全体」を受け付けた。保存は試合が終わったとき
    Marked,
    Failed,
}

enum ToDetect {
    Reset,
    Frame(u32, Ticks, Box<GpuScreen>),
}

pub struct Engine {
    pub tx: Sender<Msg>,
    pub status: Arc<Mutex<Status>>,
    pub thread: std::thread::JoinHandle<()>,
}

pub fn start(notify: impl Fn(Notice) + Send + 'static) -> Engine {
    let (tx, rx) = channel();
    let status = Arc::new(Mutex::new(Status { mic_db: -100., discord_db: -100., ..Default::default() }));
    let (t, s) = (tx.clone(), status.clone());
    let thread = std::thread::Builder::new()
        .name("core".into())
        .spawn(move || {
            crate::com_init();
            Core::new(t, s, Box::new(notify)).run(rx);
        })
        .expect("thread");
    Engine { tx, status, thread }
}

/// 起動中の Apex のウィンドウ。タイトルとクラス名だけを見る。
fn find_game() -> Option<isize> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let out = &mut *(l.0 as *mut (String, Option<isize>));
        let mut b = [0u16; 128];
        if !IsWindowVisible(h).as_bool() {
            return true.into();
        }
        let n = GetWindowTextW(h, &mut b) as usize;
        if String::from_utf16_lossy(&b[..n]).trim() != out.0 {
            return true.into();
        }
        let n = GetClassNameW(h, &mut b) as usize;
        let class = String::from_utf16_lossy(&b[..n]);
        // 同名フォルダのエクスプローラーやブラウザを除く
        if ["CabinetWClass", "ApplicationFrameWindow"].contains(&class.as_str()) || class.starts_with("Chrome_") || class.starts_with("Mozilla") {
            return true.into();
        }
        out.1 = Some(h.0 as isize);
        false.into()
    }
    let title = std::env::var("APEXCLIP_TITLE").unwrap_or_else(|_| "Apex Legends".into());
    let mut out = (title, None);
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut out as *mut _ as isize));
    }
    out.1
}

struct Live {
    hwnd: isize,
    cap: Capture,
    audio: Audio,
}

/// 声が続いているかの判定 (50ms ごとに 1 回)。
#[derive(Default)]
struct Voice {
    hits: u32,
    quiet: u32,
}
impl Voice {
    /// 直近に短い間隔で 4 回 (約 0.2 秒) 閾値を超えたら 1 度だけ true。静かになるまで再発火しない。
    fn step(&mut self, loud: bool) -> bool {
        if loud {
            self.hits += 1;
            self.quiet = 0;
        } else {
            self.quiet += 1;
            if self.quiet >= 6 {
                self.hits = 0;
            }
        }
        self.hits == 4 && loud
    }
}

struct Core {
    tx: Sender<Msg>,
    status: Arc<Mutex<Status>>,
    notify: Box<dyn Fn(Notice) + Send>,
    cfg: Config,
    rec: Recorder,
    live: Option<Live>,
    /// 録画を作り直すたびに増やし、古いスレッドからの遅れた通知を無視する
    gen: u32,
    paused: bool,
    in_match: bool,
    error: Option<String>,
    detector_error: Option<String>,
    /// 試合が終わったら録画を作り直す (画質の変更)
    restart: bool,
    last_hwnd: isize,
    warn: String,
    retry: Instant,
    detect: SyncSender<ToDetect>,
    voice: [Voice; 2],
    kills: u32,
    /// この試合の順位・キル数のクリップを、優勝した時点で済ませたか
    ended: [bool; 2],
    /// 検出が追いつかず捨てたコマ数
    skipped: u32,
    state: Option<(State, bool)>,
}

impl Core {
    fn new(tx: Sender<Msg>, status: Arc<Mutex<Status>>, notify: Box<dyn Fn(Notice) + Send>) -> Self {
        let cfg = Config::load();
        set_language(cfg.language);
        crate::recorder::recover(&cfg.save_dir);
        let (dtx, drx) = sync_channel(2);
        let t = tx.clone();
        std::thread::Builder::new().name("detect".into()).spawn(move || detect_loop(drx, t)).expect("thread");
        Self {
            tx,
            status,
            notify,
            rec: Recorder::new(cfg.clone(), crate::local_time),
            cfg,
            live: None,
            gen: 0,
            paused: false,
            in_match: false,
            error: None,
            detector_error: None,
            restart: false,
            last_hwnd: 0,
            warn: String::new(),
            retry: Instant::now(),
            detect: dtx,
            voice: Default::default(),
            kills: 0,
            ended: [false; 2],
            skipped: 0,
            state: None,
        }
    }

    fn run(&mut self, rx: Receiver<Msg>) {
        let mut tick = Instant::now();
        let mut n = 0u64;
        loop {
            match rx.recv_timeout(tick.saturating_duration_since(Instant::now())) {
                Ok(Msg::Quit) => break,
                Ok(m) => self.handle(m),
                Err(RecvTimeoutError::Timeout) => {}
                Err(_) => break,
            }
            if Instant::now() >= tick {
                // ゲームがないときは 1 秒に 1 回だけ起きる
                tick = Instant::now() + Duration::from_millis(if self.live.is_some() { 50 } else { 1000 });
                self.tick(n);
                n += 1;
            }
        }
        self.end_game();
    }

    fn tick(&mut self, n: u64) {
        if let Some(l) = &self.live {
            let v = self.cfg.rule(EventKind::Voice).enabled;
            let (m, d) = (l.audio.mic.db(), l.audio.discord.db());
            let a = self.voice[0].step(v && self.cfg.voice_mic && m >= self.cfg.voice_mic_db);
            let b = self.voice[1].step(v && self.cfg.voice_discord && d >= self.cfg.voice_discord_db);
            if a || b {
                self.fire(EventKind::Voice, crate::audio::now());
            }
        }
        if let (0, Some(l)) = (n % 10, &self.live) {
            if let Some(s) = l.cap.snapshot() {
                let f = ToDetect::Frame(self.gen, s.t, Box::new(l.cap.screen(s)));
                match self.detect.try_send(f) {
                    Ok(()) => {}
                    Err(TrySendError::Full(_)) => self.skipped += 1,
                    Err(TrySendError::Disconnected(_)) => {
                        self.warn = tr("イベント検出を開始できません", "Could not start event detection").into();
                    }
                }
            }
        }
        if n % 1200 == 0 && self.skipped > 0 {
            log(&format!("detector skipped {} frames", std::mem::take(&mut self.skipped)));
        }
        let r = self.rec.tick(crate::audio::now());
        self.saved(r);
        if self.restart && !self.in_match && !self.rec.saving() {
            self.suspend();
        }
        if self.live.is_none() || n % 20 == 0 {
            self.watch();
        }
        self.publish();
    }

    /// ゲームの起動・終了に合わせて録画を始める・止める。
    fn watch(&mut self) {
        if let Some(l) = &self.live {
            if unsafe { IsWindow(Some(HWND(l.hwnd as _))).as_bool() } {
                return;
            }
            self.end_game();
        }
        if Instant::now() < self.retry {
            return;
        }
        let Some(hwnd) = find_game() else {
            if self.error.take().is_some() {
                self.end_game();
            }
            return;
        };
        self.gen += 1;
        let gen = self.gen;
        let t = self.tx.clone();
        let sink: crate::video::Sink = Arc::new(move |o| {
            let _ = t.send(Msg::Video(gen, o));
        });
        match Capture::start(hwnd, self.cfg.quality, sink) {
            Ok(cap) => {
                let audio = self.start_audio();
                self.live = Some(Live { hwnd, cap, audio });
                self.error = None;
                // 一時的な中断からの再開なら、試合の状態を引き継ぐ
                if hwnd != self.last_hwnd {
                    let _ = self.detect.send(ToDetect::Reset);
                }
                self.last_hwnd = hwnd;
                log("capture started");
            }
            Err(e) => self.fail(format!("{e:#}")),
        }
    }

    fn fail(&mut self, e: String) {
        log(&format!("capture error: {e}"));
        self.suspend();
        self.error = Some(e);
        self.retry = Instant::now() + Duration::from_secs(3);
    }

    fn start_audio(&self) -> Audio {
        let (t, gen) = (self.tx.clone(), self.gen);
        let voice = self.cfg.rule(EventKind::Voice).enabled;
        let o = Options {
            mix_mic: self.cfg.record_mic,
            open_mic: self.cfg.record_mic || (voice && self.cfg.voice_mic),
            meter_discord: voice && self.cfg.voice_discord,
        };
        Audio::start(o, move |p| {
            let _ = t.send(Msg::Audio(gen, p));
        })
    }

    /// 録画を止める。試合の録画は続きを待つ。
    fn suspend(&mut self) {
        if self.live.take().is_some() {
            log("capture stopped");
        }
        self.gen += 1;
        self.restart = false;
        let r = self.rec.reset(None);
        self.saved(r);
    }
    /// ゲームが終わった。すべて保存して片付ける。
    fn end_game(&mut self) {
        self.suspend();
        self.in_match = false;
        self.last_hwnd = 0;
        let r = self.rec.finish();
        self.saved(r);
    }

    fn handle(&mut self, m: Msg) {
        match m {
            Msg::Video(g, o) if g == self.gen => match o {
                Out::Format(f) => {
                    log(&format!("video {}x{}", f.width, f.height));
                    let r = self.rec.reset(Some(f));
                    self.saved(r);
                }
                Out::Packet(p) => {
                    let r = self.rec.push(p);
                    self.saved(r);
                }
                Out::Lost(e) => self.fail(e),
            },
            Msg::Audio(g, p) if g == self.gen => {
                let r = self.rec.push(p);
                self.saved(r);
            }
            Msg::Detected(g, ev, kills, in_match) if g == self.gen => {
                self.in_match = in_match;
                self.kills = kills;
                for (t, e) in ev {
                    self.event(e, (t * TICKS as f64) as Ticks);
                }
            }
            Msg::Detector(e) => self.detector_error = e,
            Msg::Clip => {
                if self.live.is_some() {
                    self.fire(EventKind::Manual, crate::audio::now());
                    if self.cfg.rule(EventKind::Manual).whole_match && self.rec.in_game() && self.cfg.sound_cue {
                        (self.notify)(Notice::Marked);
                    }
                }
            }
            Msg::TogglePause => {
                // 止めるのは自動保存だけ。手動保存はいつでも使える
                self.paused = !self.paused;
                self.join();
            }
            Msg::Reload => {
                // 読めないときは今の設定のまま続ける
                let c = match Config::try_load() {
                    Ok(Some(c)) => c,
                    Ok(None) => return,
                    Err(e) => return log(&format!("config: {e:#}")),
                };
                let k = |c: &Config| (c.record_mic, c.voice_mic, c.voice_discord, c.rule(EventKind::Voice).enabled);
                let audio = k(&c) != k(&self.cfg);
                self.restart |= c.quality != self.cfg.quality && self.live.is_some();
                set_language(c.language);
                self.cfg = c.clone();
                self.rec.set_config(c);
                self.join();
                if audio && self.live.is_some() {
                    let a = self.start_audio();
                    self.live.as_mut().unwrap().audio = a;
                }
            }
            _ => {}
        }
        if self.state != Some((self.current(), self.live.is_some())) {
            self.publish();
        }
    }

    /// 試合中に設定が変わったら、試合全体の録画をそこから始める。
    fn join(&mut self) {
        if self.in_match && self.live.is_some() {
            let r = self.rec.match_resume(crate::audio::now(), !self.paused);
            self.saved(r);
        }
    }
    /// 順位とキル数。優勝と試合終了のどちらでも調べ、1 試合に 1 回だけ残す。
    fn standing(&mut self, place: Option<u32>, kills: u32, t: Ticks) {
        let hit = [
            (EventKind::Placement, place.map_or(false, |p| p <= self.cfg.rule(EventKind::Placement).threshold)),
            (EventKind::KillCount, kills >= self.cfg.rule(EventKind::KillCount).threshold),
        ];
        for (i, (k, hit)) in hit.into_iter().enumerate() {
            if hit && !std::mem::replace(&mut self.ended[i], true) {
                self.fire(k, t);
            }
        }
    }

    fn event(&mut self, e: Event, t: Ticks) {
        log(&format!("event {e:?}"));
        self.rec.set_kills(self.kills);
        // 検出は平均して半周期ほど遅れる
        let t = t - TICKS / 4;
        match e {
            Event::MatchStart => {
                self.ended = [false; 2];
                let r = self.rec.match_start(t, !self.paused);
                self.saved(r);
            }
            Event::Knock => self.fire(EventKind::Knock, t),
            Event::Kill => self.fire(EventKind::Kill, t),
            Event::Knocked => self.fire(EventKind::Knocked, t),
            Event::Killed => self.fire(EventKind::Killed, t),
            Event::Champion => {
                self.fire(EventKind::Champion, t);
                self.standing(Some(1), self.kills, t);
            }
            Event::KillLeader => self.fire(EventKind::KillLeader, t),
            Event::MatchEnd { placement, kills } => {
                self.rec.set_kills(kills);
                self.standing(placement, kills, t);
                let r = self.rec.match_end(t);
                self.saved(r);
            }
        }
    }

    fn fire(&mut self, k: EventKind, t: Ticks) {
        if self.paused && k != EventKind::Manual {
            return;
        }
        let r = self.rec.trigger(k, t);
        self.saved(r);
    }
    fn save_error(&mut self, e: anyhow::Error) {
        log(&format!("save error: {e:#}"));
        self.warn = tr("保存できませんでした", "Could not save the clip").into();
        (self.notify)(Notice::Failed);
    }
    fn saved(&mut self, r: Vec<Result<PathBuf>>) {
        for r in r {
            match r {
                Ok(p) => {
                    log(&format!("saved {}", p.display()));
                    let mut s = self.status.lock().unwrap();
                    s.last_clip = Some(p.to_string_lossy().into_owned());
                    s.saved_count += 1;
                    drop(s);
                    self.warn.clear();
                    if self.cfg.sound_cue {
                        (self.notify)(Notice::Saved);
                    }
                }
                Err(e) => self.save_error(e),
            }
        }
    }

    fn current(&self) -> State {
        if self.paused {
            State::Paused
        } else if self.error.is_some() || (self.live.is_some() && self.detector_error.is_some()) {
            State::Error
        } else if self.live.is_none() {
            State::Waiting
        } else if self.in_match {
            State::InMatch
        } else {
            State::Ready
        }
    }

    fn publish(&mut self) {
        let st = self.current();
        let mut s = self.status.lock().unwrap();
        s.state = st;
        s.message = self.error.clone().or_else(|| self.detector_error.clone()).unwrap_or_else(|| self.warn.clone());
        s.buffer_s = if self.live.is_some() { self.rec.buffered_s() } else { 0. };
        s.saving = self.rec.saving();
        s.kills = self.kills;
        (s.mic_db, s.discord_db) = self.live.as_ref().map_or((-100., -100.), |l| (l.audio.mic.db(), l.audio.discord.db()));
        drop(s);
        let now = (st, self.live.is_some());
        if self.state != Some(now) {
            self.state = Some(now);
            (self.notify)(Notice::State(now.0, now.1));
        }
    }
}

fn detect_loop(rx: Receiver<ToDetect>, tx: Sender<Msg>) {
    crate::com_init();
    background_thread();
    let mut det: Option<Detector> = None;
    let (mut n, mut sum, mut max) = (0u32, 0u128, 0u128);
    while let Ok(m) = rx.recv() {
        match m {
            ToDetect::Reset => {
                det = match Detector::new() {
                    Ok(d) => Some(d),
                    Err(e) => {
                        log(&format!("detector: {e:#}"));
                        None
                    }
                };
                let e = det.is_none().then(|| tr("Windows の日本語 OCR が必要です", "Windows Japanese OCR is required").to_string());
                let _ = tx.send(Msg::Detector(e));
            }
            ToDetect::Frame(g, t, mut s) => {
                let Some(d) = &mut det else { continue };
                let at = Instant::now();
                let r = d.step(t as f64 / TICKS as f64, &mut *s);
                let ms = at.elapsed().as_millis();
                (n, sum, max) = (n + 1, sum + ms, max.max(ms));
                if n == 600 {
                    log(&format!("detector: {} ms on average, {max} ms at most", sum / n as u128));
                    (n, sum, max) = (0, 0, 0);
                }
                for s in d.unknown.drain(..) {
                    log(&format!("unrecognised notice: {s}"));
                }
                match r {
                    Ok(ev) => {
                        let _ = tx.send(Msg::Detected(g, ev, d.kills(), d.in_match()));
                    }
                    Err(e) => log(&format!("detect: {e:#}")),
                }
            }
        }
    }
}

/// ゲームに CPU を譲る (低優先度 + 省電力コア)。
fn background_thread() {
    use windows::Win32::System::Threading::*;
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
        let s = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        };
        let _ = SetThreadInformation(GetCurrentThread(), ThreadPowerThrottling, &s as *const _ as _, std::mem::size_of_val(&s) as u32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn voice_needs_sustained_level_and_rearms_after_silence() {
        let mut v = Voice::default();
        let mut run = |p: &str| p.chars().filter(|c| v.step(*c == '#')).count();
        assert_eq!(run("#......#......"), 0); // 単発のノイズ
        assert_eq!(run("#.##.###########"), 1);
        assert_eq!(run("......####"), 1);
    }
}
