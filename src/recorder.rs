//! 直近の映像を RAM に保持し、イベントの前後だけをファイルに書き出す。
use crate::config::{Config, EventKind};
use crate::library::{self, Meta, PART_EXT};
use crate::mp4::{Packet, Ticks, VideoFormat, Writer, TICKS};
use anyhow::{anyhow, Result};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

/// 検出の遅れ (確かめてから出すキルで最大 6 秒) とキーフレーム間隔の分だけ余分に持つ
const MARGIN: Ticks = 9 * TICKS;
/// 音声は映像より遅れて届くので、終了時刻を過ぎてもこれだけ待つ
const GRACE: Ticks = TICKS / 2;
/// 連続イベントで際限なく伸びるのを防ぐ
const MAX_CLIP: Ticks = 600 * TICKS;
/// 降下を検出した時点から、さらにこれだけ遡る。降下船を出るところから入るように
const MATCH_LEAD: Ticks = 10 * TICKS;
/// 降下に気付くのが遅れても、ここまでは遡れるようにする
const MATCH_REACH: Ticks = 40 * TICKS;
/// 順位とキル数は、全滅から少し遅れて決まる
const END_DELAY: Ticks = 20 * TICKS;
const MATCH_TAIL: Ticks = 5 * TICKS;
/// これより空きが少なければ、上限前でも古いクリップから消す
const MIN_FREE: u64 = 2_000_000_000;

struct Job {
    w: Writer,
    part: PathBuf,
    start: Ticks,
    end: Ticks,
    meta: Meta,
}

/// 進行中の試合。解像度が変わると 1 つのファイルには書けないので分割して持つ。
#[derive(Default)]
struct Match {
    events: Vec<EventKind>,
    /// 書き終えた断片
    done: Vec<(PathBuf, Meta)>,
    job: Option<Job>,
}

/// ローカル時刻 ("2026-12-22", "15-04-05")
pub type Clock = fn() -> (String, String);
pub type Saved = Vec<Result<PathBuf>>;

pub struct Recorder {
    cfg: Config,
    clock: Clock,
    fmt: Option<VideoFormat>,
    ring: VecDeque<Packet>,
    clip: Option<Job>,
    game: Option<Match>,
    /// 映像・音声を通じた最新時刻
    now: Ticks,
    kills: u32,
    seq: u32,
}

fn is_key(p: &Packet) -> bool {
    p.video && p.key
}

impl Recorder {
    pub fn new(cfg: Config, clock: Clock) -> Self {
        Self { cfg, clock, fmt: None, ring: VecDeque::new(), clip: None, game: None, now: 0, kills: 0, seq: 0 }
    }
    pub fn set_config(&mut self, c: Config) {
        self.cfg = c;
    }
    pub fn set_kills(&mut self, k: u32) {
        self.kills = k;
    }
    pub fn saving(&self) -> bool {
        self.clip.is_some() || self.game.as_ref().map_or(false, |g| !g.events.is_empty())
    }
    pub fn buffered_s(&self) -> f32 {
        let last = self.ring.iter().rev().find(|p| p.video).map_or(0, |p| p.pts);
        let first = self.ring.iter().find(|p| is_key(p)).map_or(last, |p| p.pts);
        (last - first) as f32 / TICKS as f32
    }
    fn keep(&self) -> Ticks {
        let on = self.cfg.events.iter().filter(|e| e.1.enabled);
        let need = on.map(|(k, e)| match k {
            _ if e.whole_match => MATCH_REACH.max(e.pre_s as Ticks * TICKS),
            EventKind::Placement | EventKind::KillCount => e.pre_s as Ticks * TICKS + END_DELAY,
            _ => e.pre_s as Ticks * TICKS,
        });
        need.max().unwrap_or(0).max(MATCH_LEAD) + MARGIN
    }

    /// 解像度の変更や一時的な中断。試合の録画は断片として残し、映像が戻れば続ける。
    pub fn reset(&mut self, fmt: Option<VideoFormat>) -> Saved {
        let mut out = vec![];
        if let Some(j) = self.clip.take() {
            self.close(j, &mut out);
        }
        if let Some(j) = self.game.as_mut().and_then(|g| g.job.take()) {
            let ended = j.end != Ticks::MAX;
            self.end_segment(j, &mut out);
            if ended {
                self.close_match(&mut out);
            }
        }
        self.ring.clear();
        self.fmt = fmt;
        out
    }

    /// ゲームの終了。すべて閉じて保存する。
    pub fn finish(&mut self) -> Saved {
        let mut out = self.reset(None);
        self.close_match(&mut out);
        out
    }

    pub fn push(&mut self, p: Packet) -> Saved {
        let mut out = vec![];
        self.now = self.now.max(p.pts);
        if let Some(j) = &mut self.clip {
            if p.pts <= j.end {
                if let Err(e) = j.w.push(&p) {
                    // ディスク不足など。書けたところまで残す
                    out.push(Err(e));
                    let j = self.clip.take().unwrap();
                    self.close(j, &mut out);
                }
            }
        }
        if let Some(j) = self.game.as_mut().and_then(|g| g.job.as_mut()) {
            if p.pts <= j.end {
                if let Err(e) = j.w.push(&p) {
                    out.push(Err(e));
                    let j = self.game.as_mut().unwrap().job.take().unwrap();
                    self.end_segment(j, &mut out);
                    self.close_match(&mut out);
                }
            }
        }
        let resume = is_key(&p) && self.game.as_ref().map_or(false, |g| g.job.is_none());
        self.ring.push_back(p);
        if resume {
            // 中断していた試合の続き
            match self.open(self.now, Ticks::MAX, self.game.as_ref().unwrap().events.clone()) {
                Ok(j) => self.game.as_mut().unwrap().job = Some(j),
                Err(e) => {
                    out.push(Err(e));
                    self.close_match(&mut out);
                }
            }
        }
        self.advance(self.now, &mut out);

        // 先頭がキーフレームになる位置で、期限より古い分を捨てる
        let limit = self.now - self.keep();
        while let Some(i) = self.ring.iter().skip(1).position(is_key) {
            if self.ring[i + 1].pts > limit {
                break;
            }
            self.ring.drain(..=i);
        }
        // 最小化などで映像が来ない間は、キーフレームを待たずに時間で捨てる
        while self.ring.front().map_or(false, |p| p.pts < limit - 2 * TICKS) {
            self.ring.pop_front();
        }
        out
    }

    /// 期限を過ぎたものを閉じる。映像も音声も来ないときのため、時計からも呼ぶ。
    pub fn tick(&mut self, now: Ticks) -> Saved {
        let mut out = vec![];
        self.advance(now - TICKS, &mut out);
        out
    }
    fn advance(&mut self, now: Ticks, out: &mut Saved) {
        if self.clip.as_ref().map_or(false, |j| now > j.end + GRACE) {
            let j = self.clip.take().unwrap();
            self.close(j, out);
        }
        let over = self.game.as_ref().and_then(|g| g.job.as_ref()).map_or(false, |j| j.end != Ticks::MAX && now > j.end + GRACE);
        if over {
            let j = self.game.as_mut().unwrap().job.take().unwrap();
            self.end_segment(j, out);
            self.close_match(out);
        }
    }

    fn open(&mut self, start: Ticks, end: Ticks, events: Vec<EventKind>) -> Result<Job> {
        let fmt = self.fmt.clone().ok_or_else(|| anyhow!("no video yet"))?;
        let k = self
            .ring
            .iter()
            .rposition(|p| is_key(p) && p.pts <= start)
            .or_else(|| self.ring.iter().position(is_key))
            .ok_or_else(|| anyhow!("buffer is empty"))?;
        let t0 = self.ring[k].pts;
        let dir = self.cfg.save_dir.clone();
        std::fs::create_dir_all(&dir)?;
        if self.cfg.max_gb > 0 && library::free_space(&dir).map_or(false, |f| f < MIN_FREE) {
            library::rotate(&dir, library::used(&dir).saturating_sub(MIN_FREE));
        }
        self.seq += 1;
        let part = dir.join(format!("~{}-{}.{PART_EXT}", std::process::id(), self.seq));
        let meta = Meta { events, kills: self.kills, duration_s: 0. };
        let w = Writer::create(&part, fmt, t0, &meta)?;
        let mut j = Job { w, part, start: t0, end, meta };
        for p in &self.ring {
            if p.pts >= t0 && p.pts <= end {
                if let Err(e) = j.w.push(p) {
                    discard(j);
                    return Err(e);
                }
            }
        }
        Ok(j)
    }

    fn close(&mut self, j: Job, out: &mut Saved) {
        let Job { w, part, mut meta, .. } = j;
        meta.kills = self.kills;
        meta.duration_s = w.duration_s();
        if let Err(e) = w.finish(&meta) {
            out.push(Err(e)); // 断片化 MP4 としては再生できるので、そのまま残す
        }
        out.push(self.publish(&part, &meta));
    }

    fn end_segment(&mut self, j: Job, out: &mut Saved) {
        let Job { w, part, mut meta, .. } = j;
        meta.duration_s = w.duration_s();
        if let Err(e) = w.finish(&meta) {
            out.push(Err(e));
        }
        if let Some(g) = &mut self.game {
            g.done.push((part, meta));
        }
    }
    fn close_match(&mut self, out: &mut Saved) {
        let Some(g) = self.game.take() else { return };
        for (part, mut meta) in g.done {
            if g.events.is_empty() {
                let _ = std::fs::remove_file(&part);
                continue;
            }
            meta.events = g.events.clone();
            meta.kills = self.kills;
            if let Err(e) = library::write_meta(&part, &meta) {
                out.push(Err(e));
            }
            out.push(self.publish(&part, &meta));
        }
    }

    /// 書き終えた一時ファイルに正式な名前を付ける。
    fn publish(&self, part: &Path, meta: &Meta) -> Result<PathBuf> {
        let (d, t) = (self.clock)();
        let name = library::render_name(&self.cfg.name_template, &d, &t, headline(&meta.events).label(), meta.kills);
        let dir = part.parent().unwrap_or(&self.cfg.save_dir);
        let path = library::unique_path(dir, &name);
        std::fs::rename(part, &path)?;
        if self.cfg.max_gb > 0 {
            library::rotate(dir, self.cfg.max_gb as u64 * 1_000_000_000);
        }
        Ok(path)
    }

    /// イベント発生。t は発生時刻。
    pub fn trigger(&mut self, kind: EventKind, t: Ticks) -> Saved {
        let mut out = vec![];
        let r = self.cfg.rule(kind);
        if !r.enabled {
            return out;
        }
        if r.whole_match {
            if let Some(g) = &mut self.game {
                if add(&mut g.events, kind) {
                    // 異常終了しても「残すべき録画」とわかるよう、すぐ書き込む
                    let parts = g.done.iter().map(|d| &d.0).chain(g.job.as_ref().map(|j| &j.part));
                    let meta = Meta { events: g.events.clone(), ..Default::default() };
                    for p in parts {
                        let _ = library::write_meta(p, &meta);
                    }
                    if let Some(j) = &mut g.job {
                        j.meta.events = g.events.clone();
                    }
                }
                return out;
            }
            if kind == EventKind::FullMatch {
                return out;
            }
            // 試合の途中から起動した場合は、せめて前後の秒数で残す
        }
        let start = t - r.pre_s as Ticks * TICKS;
        let end = t + r.post_s as Ticks * TICKS;
        if let Some(j) = &mut self.clip {
            if start <= j.end && end - j.start <= MAX_CLIP {
                if add(&mut j.meta.events, kind) {
                    let _ = library::write_meta(&j.part, &j.meta);
                }
                // すでに終端を過ぎていたら、足りない分をリングから補うため作り直す
                let gap = end > j.end && self.now > j.end;
                j.end = j.end.max(end);
                if start >= j.start - TICKS && !gap {
                    return out;
                }
                let (s, e, ev) = (start.min(j.start), j.end, j.meta.events.clone());
                let have = self.ring.iter().find(|p| is_key(p)).map_or(Ticks::MAX, |p| p.pts);
                let old = self.clip.take().unwrap();
                if have <= old.start || (!gap && have < old.start) {
                    match self.open(s, e, ev) {
                        Ok(n) => {
                            self.clip = Some(n);
                            discard(old);
                        }
                        Err(_) => self.clip = Some(old),
                    }
                    return out;
                }
                if !gap {
                    self.clip = Some(old);
                    return out;
                }
                self.close(old, &mut out); // 作り直せないほど長い。区切って次を始める
            } else {
                let old = self.clip.take().unwrap();
                self.close(old, &mut out);
            }
        }
        match self.open(start, end, vec![kind]) {
            Ok(j) => self.clip = Some(j),
            Err(e) => out.push(Err(e)),
        }
        out
    }

    /// 試合全体を残す録画が動いているか
    pub fn in_game(&self) -> bool {
        self.game.is_some()
    }

    /// auto = false なら自動保存は休みで、手動のためにだけ録る。
    pub fn match_start(&mut self, t: Ticks, auto: bool) -> Saved {
        let mut out = vec![];
        // 前の試合の余韻を録っている途中なら、そこで区切る
        if let Some(j) = self.game.as_mut().and_then(|g| g.job.take()) {
            self.end_segment(j, &mut out);
        }
        self.close_match(&mut out);
        self.kills = 0;
        self.match_join(t, auto, &mut out);
        out
    }
    /// 試合中に「試合全体」が選ばれた、または自動保存が再開された。そこから先を録る。
    pub fn match_resume(&mut self, t: Ticks, auto: bool) -> Saved {
        let mut out = vec![];
        self.match_join(t, auto, &mut out);
        out
    }
    fn match_join(&mut self, t: Ticks, auto: bool, out: &mut Saved) {
        let on = |e: &EventKind| self.cfg.events.get(e).map_or(false, |r| r.enabled && r.whole_match);
        if !self.cfg.events.keys().any(|k| on(k) && (auto || *k == EventKind::Manual)) {
            return;
        }
        let full = auto && on(&EventKind::FullMatch);
        if let Some(g) = &mut self.game {
            // すべて残す設定に変わった。すでに録っている分も残る
            if full && add(&mut g.events, EventKind::FullMatch) {
                if let Some(j) = &mut g.job {
                    j.meta.events = g.events.clone();
                    let _ = library::write_meta(&j.part, &j.meta);
                }
            }
            return;
        }
        let events = if full { vec![EventKind::FullMatch] } else { vec![] };
        match self.open(t - MATCH_LEAD, Ticks::MAX, events.clone()) {
            Ok(j) => self.game = Some(Match { events, done: vec![], job: Some(j) }),
            Err(e) => out.push(Err(e)),
        }
    }
    pub fn match_end(&mut self, t: Ticks) -> Saved {
        let mut out = vec![];
        match self.game.as_mut().map(|g| g.job.as_mut()) {
            Some(Some(j)) => j.end = t + MATCH_TAIL,
            Some(None) => self.close_match(&mut out),
            None => {}
        }
        out
    }
}

fn discard(j: Job) {
    drop(j.w);
    let _ = std::fs::remove_file(&j.part);
}

fn add(v: &mut Vec<EventKind>, k: EventKind) -> bool {
    let new = !v.contains(&k);
    if new {
        v.push(k);
    }
    new
}

/// ファイル名に使う代表イベント。
fn headline(v: &[EventKind]) -> EventKind {
    use EventKind::*;
    [FullMatch, Champion, Manual, KillLeader, KillCount, Placement, Kill, Knock, Killed, Knocked, Voice]
        .into_iter()
        .find(|k| v.contains(k))
        .unwrap_or(Manual)
}

/// 前回異常終了したときの書きかけを、再生できる形で救済する。
pub fn recover(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.extension().map_or(true, |x| x != PART_EXT) {
            continue;
        }
        let Some(m) = library::read_meta(&p) else { continue };
        if m.events.is_empty() {
            let _ = std::fs::remove_file(&p);
        } else {
            let stem = format!("recovered_{}", p.file_stem().unwrap_or_default().to_string_lossy().trim_start_matches('~'));
            let _ = std::fs::rename(&p, library::unique_path(dir, &stem));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::EventRule;

    /// 60fps・1 秒 GOP の映像と、0.2 秒遅れて届く音声 (本物と同じく key: true)
    fn feed_av(r: &mut Recorder, from: i64, to: i64, video: bool) -> Vec<PathBuf> {
        let mut out = vec![];
        for i in from * 60..to * 60 {
            let t = i * TICKS / 60;
            if video {
                let p = Packet { video: true, key: i % 60 == 0, pts: t, data: vec![0, 0, 0, 1, 0x65].into() };
                out.extend(r.push(p));
            }
            let (a, b) = (((t - TICKS / 60) * 3 / 640_000), (t * 3 / 640_000));
            if b > a {
                let p = Packet { video: false, key: true, pts: b * 640_000 / 3 - TICKS / 5, data: vec![0; 8].into() };
                out.extend(r.push(p));
            }
        }
        out.into_iter().map(|x| x.unwrap()).collect()
    }
    fn feed(r: &mut Recorder, from: i64, to: i64) -> Vec<PathBuf> {
        feed_av(r, from, to, true)
    }
    fn fmt(w: u32) -> VideoFormat {
        VideoFormat { width: w, height: 64, sps: vec![0x67, 77, 0, 30], pps: vec![0x68, 1] }
    }
    fn ok(v: Saved) -> Vec<PathBuf> {
        v.into_iter().map(|x| x.unwrap()).collect()
    }
    fn whole(c: &mut Config) {
        c.events.insert(EventKind::Champion, EventRule { enabled: true, whole_match: true, ..Default::default() });
    }
    /// 最初の映像サンプルがキーフレームか (stss の先頭が 1)
    fn starts_on_key(p: &Path) -> bool {
        let b = std::fs::read(p).unwrap();
        let i = b.windows(4).rposition(|w| w == b"stss").unwrap();
        b[i + 12..i + 16] == [0, 0, 0, 1]
    }
    fn setup(n: &str, f: impl Fn(&mut Config)) -> Recorder {
        let d = std::env::temp_dir().join(format!("apexclip-rec-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut c = Config { save_dir: d, name_template: "{event}".into(), ..Config::default() };
        f(&mut c);
        let mut r = Recorder::new(c, || ("D".into(), "T".into()));
        r.reset(Some(fmt(64)));
        r
    }
    fn secs(r: &Path) -> f32 {
        library::read_meta(r).unwrap().duration_s
    }
    use std::path::Path;

    #[test]
    fn clip_covers_before_and_after() {
        let mut r = setup("a", |_| {});
        feed(&mut r, 0, 100);
        assert!(r.trigger(EventKind::Kill, 99 * TICKS).is_empty()); // 15 前 / 5 後
        let out = feed(&mut r, 100, 110);
        assert_eq!(out.len(), 1);
        assert!((secs(&out[0]) - 20.).abs() < 1.1, "{}", secs(&out[0]));
        assert!(r.buffered_s() >= 60. && starts_on_key(&out[0]));
        std::fs::remove_dir_all(&r.cfg.save_dir).unwrap();
    }
    #[test]
    fn near_events_merge_and_can_reach_further_back() {
        let mut r = setup("b", |_| {});
        feed(&mut r, 0, 100);
        assert!(r.trigger(EventKind::Knock, 99 * TICKS).is_empty());
        assert!(feed(&mut r, 100, 103).is_empty());
        assert!(r.trigger(EventKind::Champion, 102 * TICKS).is_empty()); // 60 前 / 15 後
        let out = feed(&mut r, 103, 130);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].file_name().unwrap(), "チャンピオン.mp4");
        assert!((secs(&out[0]) - 75.).abs() < 1.1);
        assert_eq!(std::fs::read_dir(&r.cfg.save_dir).unwrap().count(), 1); // 書きかけが残らない
        std::fs::remove_dir_all(&r.cfg.save_dir).unwrap();
    }
    #[test]
    fn whole_match_is_kept_only_when_wanted() {
        let mut r = setup("c", whole);
        feed(&mut r, 0, 50);
        assert!(r.match_start(50 * TICKS, true).is_empty());
        feed(&mut r, 50, 200);
        r.match_end(200 * TICKS);
        assert!(feed(&mut r, 200, 210).is_empty());
        assert_eq!(std::fs::read_dir(&r.cfg.save_dir).unwrap().count(), 0);
        assert!(r.match_start(210 * TICKS, true).is_empty());
        feed(&mut r, 210, 400);
        assert!(r.trigger(EventKind::Champion, 399 * TICKS).is_empty());
        r.match_end(400 * TICKS);
        let out = feed(&mut r, 400, 410);
        assert!((secs(&out[0]) - 205.).abs() < 1.1);
        std::fs::remove_dir_all(&r.cfg.save_dir).unwrap();
    }

    #[test]
    fn minimised_game_closes_clip_and_bounds_memory() {
        let mut r = setup("d", |_| {});
        feed(&mut r, 0, 100);
        assert!(r.trigger(EventKind::Kill, 100 * TICKS).is_empty());
        let out = feed_av(&mut r, 100, 800, false); // 音だけ続く
        assert_eq!(out.len(), 1);
        assert!(secs(&out[0]) < 17.);
        assert!(r.ring.len() < 90 * 50, "{}", r.ring.len());
        assert!(starts_on_key(&out[0]));
        // 音も止まっている場合は時計で閉じる
        feed(&mut r, 800, 900);
        assert!(r.trigger(EventKind::Kill, 900 * TICKS).is_empty());
        assert_eq!(ok(r.tick(910 * TICKS)).len(), 1);
        std::fs::remove_dir_all(&r.cfg.save_dir).unwrap();
    }
    #[test]
    fn whole_match_survives_format_change() {
        let mut r = setup("e", whole);
        feed(&mut r, 0, 50);
        assert!(r.match_start(50 * TICKS, true).is_empty());
        feed(&mut r, 50, 200);
        assert!(r.reset(Some(fmt(128))).is_empty());
        feed(&mut r, 200, 300);
        assert!(r.trigger(EventKind::Champion, 300 * TICKS).is_empty());
        assert!(r.match_end(300 * TICKS).is_empty());
        let out = feed(&mut r, 300, 310);
        assert_eq!(out.len(), 2);
        assert!((secs(&out[0]) - 160.).abs() < 1.5 && (secs(&out[1]) - 105.).abs() < 1.5);
        assert!(out.iter().all(|p| library::read_meta(p).unwrap().events == [EventKind::Champion]));
        std::fs::remove_dir_all(&r.cfg.save_dir).unwrap();
    }
    #[test]
    fn back_to_back_matches_are_separate() {
        let mut r = setup("f", |c| c.events.get_mut(&EventKind::FullMatch).unwrap().enabled = true);
        feed(&mut r, 0, 100);
        assert!(r.match_start(100 * TICKS, true).is_empty());
        feed(&mut r, 100, 200);
        r.match_end(200 * TICKS);
        feed(&mut r, 200, 202);
        assert_eq!(ok(r.match_start(202 * TICKS, true)).len(), 1);
        feed(&mut r, 202, 300);
        assert_eq!(ok(r.finish()).len(), 1);
        std::fs::remove_dir_all(&r.cfg.save_dir).unwrap();
    }
    #[test]
    fn manual_can_keep_the_whole_match() {
        let manual = |c: &mut Config| c.events.get_mut(&EventKind::Manual).unwrap().whole_match = true;
        // 自動保存を止めていても、手動のために試合を録る
        for auto in [true, false] {
            let mut r = setup(if auto { "h1" } else { "h2" }, manual);
            feed(&mut r, 0, 50);
            assert!(r.match_start(50 * TICKS, auto).is_empty() && r.in_game());
            feed(&mut r, 50, 100);
            assert!(r.trigger(EventKind::Manual, 100 * TICKS).is_empty());
            feed(&mut r, 100, 200);
            r.match_end(200 * TICKS);
            let out = feed(&mut r, 200, 210);
            assert_eq!(out.len(), 1);
            assert_eq!(library::read_meta(&out[0]).unwrap().events, [EventKind::Manual]);
            assert!((secs(&out[0]) - 165.).abs() < 1.1, "{}", secs(&out[0]));
            // 押さなかった試合は残さない
            assert!(r.match_start(210 * TICKS, auto).is_empty());
            feed(&mut r, 210, 300);
            r.match_end(300 * TICKS);
            assert!(feed(&mut r, 300, 310).is_empty());
            std::fs::remove_dir_all(&r.cfg.save_dir).unwrap();
        }
        // 自動保存を止めている間は、ほかの「試合全体」は録らない
        let mut r = setup("h3", whole);
        feed(&mut r, 0, 50);
        assert!(r.match_start(50 * TICKS, false).is_empty() && !r.in_game());
        std::fs::remove_dir_all(&r.cfg.save_dir).unwrap();
    }
    #[test]
    fn whole_match_chosen_during_a_match_starts_there() {
        let mut r = setup("i", |_| {});
        feed(&mut r, 0, 50);
        assert!(r.match_start(50 * TICKS, true).is_empty() && !r.in_game());
        feed(&mut r, 50, 100);
        let mut c = r.cfg.clone();
        c.events.get_mut(&EventKind::Manual).unwrap().whole_match = true;
        r.set_config(c);
        assert!(r.match_resume(100 * TICKS, true).is_empty() && r.in_game());
        assert!(r.match_resume(101 * TICKS, true).is_empty()); // 2 度目は何もしない
        r.trigger(EventKind::Manual, 100 * TICKS);
        feed(&mut r, 100, 150);
        r.match_end(150 * TICKS);
        let out = feed(&mut r, 150, 160);
        assert!((secs(&out[0]) - 65.).abs() < 1.1);
        std::fs::remove_dir_all(&r.cfg.save_dir).unwrap();
    }
    #[test]
    fn late_start_still_reaches_the_drop() {
        // 降下から 25 秒遅れて試合とわかっても、降下の 10 秒前から残る
        let mut r = setup("j", |c| {
            c.events.values_mut().for_each(|e| e.enabled = false);
            c.events.get_mut(&EventKind::FullMatch).unwrap().enabled = true;
        });
        feed(&mut r, 0, 100);
        assert!(r.match_start(75 * TICKS, true).is_empty());
        feed(&mut r, 100, 200);
        r.match_end(200 * TICKS);
        let out = feed(&mut r, 200, 210);
        assert!((secs(&out[0]) - 140.).abs() < 1.1, "{}", secs(&out[0]));
        std::fs::remove_dir_all(&r.cfg.save_dir).unwrap();
    }
    #[test]
    fn placement_clip_reaches_back_to_the_wipe() {
        let mut r = setup("k", |c| c.events.get_mut(&EventKind::Placement).unwrap().enabled = true);
        feed(&mut r, 0, 200);
        assert!(r.trigger(EventKind::Placement, 180 * TICKS).is_empty()); // 20 秒前の全滅。60 前 / 5 後
        let out = feed(&mut r, 200, 202);
        assert_eq!(out.len(), 1);
        assert!((secs(&out[0]) - 65.).abs() < 1.1, "{}", secs(&out[0]));
        std::fs::remove_dir_all(&r.cfg.save_dir).unwrap();
    }
    #[test]
    fn crash_keeps_match_that_earned_its_event() {
        let mut r = setup("g", whole);
        let d = r.cfg.save_dir.clone();
        feed(&mut r, 0, 100);
        r.match_start(100 * TICKS, true);
        feed(&mut r, 100, 150);
        r.trigger(EventKind::Champion, 150 * TICKS);
        drop(r); // finish せずに落ちた
        recover(&d);
        assert_eq!(library::list(&d).len(), 1);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
