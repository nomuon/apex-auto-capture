//! 画面の文字だけからイベントを判定する。ゲームのプロセスには一切触れない。
//!
//! 座標は 1920x1080 基準。文言と位置は実際の録画 (日本語 UI) から採取した。
use crate::ocr::{Line, Ocr};
use anyhow::Result;

/// ゲーム画面の切り抜きを返すもの (実機は GPU テクスチャ、検証時は動画)。
pub trait Screen {
    fn size(&self) -> (u32, u32);
    /// 矩形 (x, y, w, h) の輝度。範囲は size() 内に収めて呼ぶ。
    fn gray(&mut self, x: u32, y: u32, w: u32, h: u32) -> Result<Vec<u8>>;
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    MatchStart,
    Knock,
    Kill,
    Knocked,
    Killed,
    Champion,
    KillLeader,
    /// 試合終了。値は読み取れたものだけ入る。
    MatchEnd { placement: Option<u32>, kills: u32 },
}

#[derive(Clone, Copy)]
struct Roi {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    /// OCR 前の拡大率
    k: u32,
}
const fn roi(x: f32, y: f32, w: f32, h: f32, k: u32) -> Roi {
    Roi { x, y, w, h, k }
}
const NOTE: Roi = roi(520., 710., 880., 135., 2);
const SELF: Roi = roi(150., 915., 260., 48., 2);
const SELF_NAME: Roi = roi(168., 970., 180., 34., 3);
const TOP: Roi = roi(1460., 32., 370., 98., 2);
const FEED: Roi = roi(1260., 190., 570., 250., 1);
const MID: Roi = roi(380., 380., 1160., 260., 1);
const LOW: Roi = roi(700., 880., 520., 160., 1);
const HEAD: Roi = roi(0., 0., 1920., 195., 1);
const NAMES: Roi = roi(100., 270., 1720., 70., 2);
const CARD: Roi = roi(100., 375., 1720., 75., 2);

/// 16:9 以外で HUD がどう置かれるか。残り部隊数が読めた配置に固定する。
#[derive(Clone, Copy, PartialEq, Debug)]
enum Layout {
    /// 画面の四辺・中央に吸着
    Anchored,
    /// 中央の 16:9 領域に収まる
    Boxed,
    /// 画面全体に引き伸ばし
    Stretched,
}
const LAYOUTS: [Layout; 3] = [Layout::Anchored, Layout::Boxed, Layout::Stretched];

fn place(l: Layout, r: Roi, w: f32, h: f32) -> (u32, u32, u32, u32) {
    let s = (w / 1920.).min(h / 1080.);
    let (x, y, rw, rh) = match l {
        Layout::Stretched => (r.x * w / 1920., r.y * h / 1080., r.w * w / 1920., r.h * h / 1080.),
        Layout::Boxed => ((w - 1920. * s) / 2. + r.x * s, (h - 1080. * s) / 2. + r.y * s, r.w * s, r.h * s),
        Layout::Anchored => {
            // ROI の中心がどの帯にあるかで吸着先を決める
            let snap = |p: f32, len: f32, full: f32, size: f32| {
                let extra = size - full * s;
                let c = (p + len / 2.) / full;
                p * s + if c < 1. / 3. { 0. } else if c > 2. / 3. { extra } else { extra / 2. }
            };
            (snap(r.x, r.w, 1920., w), snap(r.y, r.h, 1080., h), r.w * s, r.h * s)
        }
    };
    let x = x.clamp(0., w - 2.) as u32;
    let y = y.clamp(0., h - 2.) as u32;
    (x, y, (rw as u32).clamp(1, w as u32 - x), (rh as u32).clamp(1, h as u32 - y))
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    Out,
    Alive,
    Dead,
    Won,
}

/// 同じ通知が数秒表示され続けるのを 1 回に数えるための記憶。
#[derive(Default)]
struct Latch {
    last: Option<f64>,
    name: String,
    /// 別名に見えた回数 (OCR の揺れ対策)
    diff: u32,
}
impl Latch {
    /// 通知が見えたとき呼ぶ。新しい通知なら true。
    fn hit(&mut self, t: f64, name: &str, gap: f64) -> bool {
        let fresh = self.last.map_or(true, |l| t - l > gap);
        self.last = Some(t);
        if fresh {
            self.name = name.into();
            self.diff = 0;
            return true;
        }
        let long = |s: &str| s.chars().count() >= 3;
        if long(name) && long(&self.name) && similarity(name, &self.name) < 0.25 {
            self.diff += 1;
            if self.diff >= 2 {
                self.name = name.into();
                self.diff = 0;
                return true;
            }
        } else {
            self.diff = 0;
            if !long(&self.name) {
                self.name = name.into();
            }
        }
        false
    }
}

pub struct Detector {
    ja: Ocr,
    en: Option<Ocr>,
    layout: Option<Layout>,
    try_layout: usize,
    size: (u32, u32),
    phase: Phase,
    tick: u64,
    squads: Option<u32>,
    /// (確定前の読み, 連続回数)
    squad_try: (u32, u32),
    top_seen: f64,
    top_hits: u32,
    kills: u32,
    knock: Latch,
    kill: Latch,
    bleed: Latch,
    leader: Latch,
    last_kill: f64,
    names: Vec<(String, u32)>,
    respawn_hits: u32,
    result: Option<ResultScreen>,
    pending: Vec<Event>,
    /// 診断ログ (領域名, 文字)
    pub trace: Option<Box<dyn FnMut(&str, &str) + Send>>,
}

struct ResultScreen {
    since: f64,
    kills: Vec<u32>,
}

impl Detector {
    pub fn new() -> Result<Self> {
        Ok(Self {
            ja: Ocr::new("ja")?,
            en: Ocr::new("en-US").ok(),
            layout: None,
            try_layout: 0,
            size: (0, 0),
            phase: Phase::Out,
            tick: 0,
            squads: None,
            squad_try: (0, 0),
            top_seen: -1e9,
            top_hits: 0,
            kills: 0,
            knock: Latch::default(),
            kill: Latch::default(),
            bleed: Latch::default(),
            leader: Latch::default(),
            last_kill: -1e9,
            names: vec![],
            respawn_hits: 0,
            result: None,
            pending: vec![],
            trace: None,
        })
    }
    pub fn in_match(&self) -> bool {
        self.phase != Phase::Out
    }
    pub fn kills(&self) -> u32 {
        self.kills
    }

    fn read(&mut self, s: &mut dyn Screen, l: Layout, tag: &str, r: Roi, digits: bool) -> Result<Vec<Line>> {
        let (w, h) = s.size();
        let (x, y, rw, rh) = place(l, r, w as f32, h as f32);
        let g = s.gray(x, y, rw, rh)?;
        // 解像度によらず 1080p 換算の文字サイズで OCR にかける
        let base = (w as f32 / 1920.).min(h as f32 / 1080.);
        let k = r.k as f32 / base;
        let (dw, dh) = ((rw as f32 * k) as u32, (rh as f32 * k) as u32);
        let img = resize(&g, rw, rh, dw, dh);
        let o = if digits { self.en.as_ref().unwrap_or(&self.ja) } else { &self.ja };
        let lines = o.read_gray(&img, dw, dh)?;
        if let Some(t) = &mut self.trace {
            t(tag, &lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" | "));
        }
        Ok(lines)
    }

    /// 0.5 秒ごとに呼ぶ。t は単調増加の秒。
    pub fn step(&mut self, t: f64, s: &mut dyn Screen) -> Result<Vec<Event>> {
        // 途中の読み取りが失敗しても、判定済みのイベントは次回に渡す
        let mut ev = std::mem::take(&mut self.pending);
        match self.scan(t, s, &mut ev) {
            Ok(()) => Ok(ev),
            Err(e) => {
                self.pending = ev;
                Err(e)
            }
        }
    }

    fn scan(&mut self, t: f64, s: &mut dyn Screen, ev: &mut Vec<Event>) -> Result<()> {
        let (w, h) = s.size();
        if w < 640 || h < 360 {
            return Ok(());
        }
        if self.size != (w, h) {
            self.size = (w, h);
            self.layout = None;
        }
        self.tick += 1;
        let wide = (w as f32 / h as f32 - 16. / 9.).abs() < 0.02;
        let l = if wide { LAYOUTS[0] } else { self.layout.unwrap_or(LAYOUTS[self.try_layout % 3]) };

        // --- 残り部隊数: 試合中かどうかの基準
        let missing = self.phase != Phase::Out && t - self.top_seen > 1.6;
        let endgame = self.squads.map_or(false, |n| n <= 3);
        let mut top = false;
        if self.tick % 2 == 0 || missing || endgame {
            let lines = self.read(s, l, "top", TOP, false)?;
            if let Some(n) = squads(&lines) {
                top = true;
                self.layout = Some(l);
                self.top_seen = t;
                self.top_hits += 1;
                if let Some(n) = n {
                    if self.count_squads(n) && self.phase != Phase::Out {
                        // 部隊数が増えた = 結果画面を見ずに次の試合へ入った
                        self.finish(ev);
                    }
                }
                if self.phase == Phase::Out && self.top_hits >= 2 {
                    self.start();
                    self.squads = n;
                    self.squad_try = (0, 0);
                    self.top_seen = t;
                    ev.push(Event::MatchStart);
                }
            } else {
                self.top_hits = 0;
                self.try_layout += 1;
            }
        }

        // --- 中央下の通知
        if matches!(self.phase, Phase::Out | Phase::Alive) {
            let lines = self.read(s, l, "note", NOTE, false)?;
            for ln in lines.iter().map(|l| l.text.as_str()).filter(|x| !x.contains([':', '：'])) {
                if let Some(i) = ln.find("をノック") {
                    if self.knock.hit(t, &ln[..i], 1.6) {
                        ev.push(Event::Knock);
                    }
                } else if let Some(i) = ln.find("を撃破") {
                    if self.kill.hit(t, &ln[..i], 1.6) {
                        self.kills += 1;
                        self.last_kill = t;
                        ev.push(Event::Kill);
                    }
                }
            }
        }

        if self.phase == Phase::Alive {
            let lines = self.read(s, l, "self", SELF, false)?;
            // 赤い点滅で途切れるので、間隔を長めに取って同じダウンとみなす
            if lines.iter().any(|l| l.text.contains("出血")) && self.bleed.hit(t, "", 15.) {
                ev.push(Event::Knocked);
            }
            if self.tick % 12 == 0 {
                self.vote_name(s, l)?;
            }
            // 新キルリーダーの告知。直前に自分がキルしていれば自分
            if t - self.last_kill < 6. {
                let lines = self.read(s, l, "feed", FEED, false)?;
                if own_leader(&lines, &self.own_name()) && self.leader.hit(t, "", 12.) {
                    ev.push(Event::KillLeader);
                }
            }
        }

        // --- HUD が消えた: 勝利 / 死亡 / 結果
        if self.phase != Phase::Out && !top && t - self.top_seen > 0.9 {
            if self.phase != Phase::Won {
                let mut hit = false;
                for (tag, r) in [("mid", MID), ("low", LOW)] {
                    hit |= self.read(s, l, tag, r, false)?.iter().any(|l| is_champion(&l.text));
                }
                if hit {
                    self.phase = Phase::Won;
                    ev.push(Event::Champion);
                }
            }
            self.check_result(t, s, ev)?;
        } else if self.phase == Phase::Dead && top && !self.names.is_empty() {
            // 観戦中も HUD は出る。左下が自分の名前に戻ったら復活
            let own = self.own_name();
            let now = self.read_name(s, l)?;
            if similarity(&now, &own) >= 0.7 {
                self.respawn_hits += 1;
                if self.respawn_hits >= 3 {
                    self.phase = Phase::Alive;
                    self.result = None;
                }
            } else {
                self.respawn_hits = 0;
            }
        }

        if self.phase != Phase::Out && t - self.top_seen > 45. {
            self.finish(ev);
        }
        Ok(())
    }

    /// 残り部隊数を更新する。試合中は減る一方なので、増加は誤読か次の試合。
    /// 次の試合とみなせるほど続けて増えていたら true。
    fn count_squads(&mut self, n: u32) -> bool {
        self.squad_try = if self.squad_try.0 == n { (n, self.squad_try.1 + 1) } else { (n, 1) };
        let seen = self.squad_try.1;
        match self.squads {
            None => self.squads = Some(n),
            Some(p) if n <= p && (p - n <= 2 || seen >= 2) => self.squads = Some(n),
            Some(p) if n > p + 3 && seen >= 6 => return true,
            _ => {}
        }
        false
    }

    fn check_result(&mut self, t: f64, s: &mut dyn Screen, ev: &mut Vec<Event>) -> Result<()> {
        // メニュー類は 16:9 領域に収まるとは限らないので、HUD と別に両方試す
        let (w, h) = s.size();
        let wide = (w as f32 / h as f32 - 16. / 9.).abs() < 0.02;
        let ls: &[Layout] = if wide { &LAYOUTS[..1] } else { &LAYOUTS[..2] };
        for &l in ls {
            let head = self.read(s, l, "head", HEAD, false)?;
            let has = |p: &str| head.iter().any(|l| l.text.contains(p));
            let wiped = has("全滅");
            let result = wiped || has("順位") || has("合計キル") || (has("チャンピオン") && (has("リザルト") || has("リサルト")));
            if !(result || has("戦闘デ") || has("戦闘テ")) {
                continue;
            }
            if result && has("チャンピオン") && self.phase == Phase::Alive {
                self.phase = Phase::Won;
                ev.push(Event::Champion);
            }
            if self.phase == Phase::Alive {
                self.phase = Phase::Dead;
                self.respawn_hits = 0;
                ev.push(Event::Killed);
            }
            if !result {
                return Ok(());
            }
            let r = self.result.get_or_insert(ResultScreen { since: t, kills: vec![] });
            let since = r.since;
            if let Some(k) = self.own_kills(s, l)? {
                self.result.as_mut().unwrap().kills.push(k);
            }
            let r = self.result.as_ref().unwrap();
            if r.kills.len() >= 3 || t - since > 6. {
                self.finish(ev);
            }
            return Ok(());
        }
        // 結果画面を閉じた
        if self.result.as_ref().map_or(false, |r| t - r.since > 2.) {
            self.finish(ev);
        }
        Ok(())
    }

    fn own_kills(&mut self, s: &mut dyn Screen, l: Layout) -> Result<Option<u32>> {
        let own = self.own_name();
        let names = self.read(s, l, "names", NAMES, true)?;
        let cards = self.read(s, l, "card", CARD, true)?;
        let Some((x, sim)) = names
            .iter()
            .map(|n| (n.x, similarity(&n.text, &own)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
        else {
            return Ok(None);
        };
        if own.is_empty() || sim < 0.6 {
            return Ok(None);
        }
        Ok(cards
            .iter()
            .filter(|c| (c.x - x).abs() < 150.)
            .find_map(|c| kda(&c.text)))
    }

    fn read_name(&mut self, s: &mut dyn Screen, l: Layout) -> Result<String> {
        let v = self.read(s, l, "name", SELF_NAME, true)?;
        Ok(v.into_iter().map(|l| l.text).max_by_key(|t| t.len()).unwrap_or_default())
    }

    fn vote_name(&mut self, s: &mut dyn Screen, l: Layout) -> Result<()> {
        let n = self.read_name(s, l)?;
        if n.chars().count() < 3 {
            return Ok(());
        }
        match self.names.iter().position(|(x, _)| similarity(x, &n) >= 0.7) {
            Some(i) => self.names[i].1 += 1,
            None if self.names.len() < 64 => self.names.push((n, 1)),
            None => {}
        }
        Ok(())
    }
    fn own_name(&self) -> String {
        self.names.iter().max_by_key(|n| n.1).map(|n| n.0.clone()).unwrap_or_default()
    }

    fn start(&mut self) {
        self.phase = Phase::Alive;
        self.kills = 0;
        self.last_kill = -1e9;
        self.bleed = Latch::default();
        self.leader = Latch::default();
        self.result = None;
        self.respawn_hits = 0;
    }

    fn finish(&mut self, ev: &mut Vec<Event>) {
        let r = self.result.take();
        let placement = if self.phase == Phase::Won {
            Some(1)
        } else {
            // 全滅した時点の残り部隊数 = 自分たちの順位
            r.as_ref().and(self.squads)
        };
        let read = r.and_then(|r| {
            let mut k = r.kills;
            k.sort_unstable();
            k.get(k.len() / 2).copied()
        });
        let kills = read.unwrap_or(self.kills);
        self.kills = kills;
        self.phase = Phase::Out;
        self.squads = None;
        self.top_hits = 0;
        ev.push(Event::MatchEnd { placement, kills });
    }
}

fn resize(g: &[u8], w: u32, h: u32, dw: u32, dh: u32) -> Vec<u8> {
    if (w, h) == (dw, dh) {
        return g.to_vec();
    }
    let axis = |n: u32, d: u32| -> Vec<(usize, usize, u32)> {
        (0..d)
            .map(|i| {
                let p = ((i as f32 + 0.5) * n as f32 / d as f32 - 0.5).clamp(0., (n - 1) as f32);
                let a = p as usize;
                (a, (a + 1).min(n as usize - 1), ((p - a as f32) * 256.) as u32)
            })
            .collect()
    };
    let (ax, ay) = (axis(w, dw), axis(h, dh));
    let w = w as usize;
    let mut out = Vec::with_capacity((dw * dh) as usize);
    for &(y0, y1, fy) in &ay {
        let (r0, r1) = (&g[y0 * w..][..w], &g[y1 * w..][..w]);
        for &(x0, x1, fx) in &ax {
            let a = r0[x0] as u32 * (256 - fx) + r0[x1] as u32 * fx;
            let b = r1[x0] as u32 * (256 - fx) + r1[x1] as u32 * fx;
            out.push(((a * (256 - fy) + b * fy) >> 16) as u8);
        }
    }
    out
}

/// OCR が数字と取り違えやすい文字を戻す。
fn digit(c: char) -> Option<u32> {
    Some(match c {
        '0'..='9' => c as u32 - 48,
        'O' | 'o' | 'ロ' | '口' | '回' | 'D' | 'Q' => 0,
        'l' | 'I' | '|' | '丨' | 'i' => 1,
        'Z' | 'z' => 2,
        'S' | 's' => 5,
        'B' | '日' => 8,
        _ => return None,
    })
}

/// 「部隊残存」があれば Some。数字も読めたら Some(Some(n))。
fn squads(lines: &[Line]) -> Option<Option<u32>> {
    let l = lines.iter().map(|l| l.text.as_str()).find(|t| t.contains("残存") || t.contains("部隊残"))?;
    let head = l.split("部").next().unwrap_or("");
    let d: Vec<u32> = head.chars().rev().map_while(|c| c.to_digit(10)).take(2).collect();
    let n = match d[..] {
        [a] => Some(a),
        [a, b] if b * 10 + a <= 30 => Some(b * 10 + a),
        // 左の素材数とくっついた場合は下 1 桁だけ信用できない
        _ => None,
    };
    Some(n.filter(|&n| n > 0))
}

fn is_champion(t: &str) -> bool {
    let u: String = t.to_uppercase().chars().filter(|c| c.is_ascii_alphabetic()).collect();
    ["CHAMPION", "HAMPION", "CHAMPIO"].iter().any(|p| u.contains(p))
}

/// "5/3/5" の先頭 (キル数)。
fn kda(t: &str) -> Option<u32> {
    let p: Vec<&str> = t.split(['/', '′', '\'']).collect();
    if p.len() != 3 || p.iter().any(|x| x.is_empty() || x.chars().count() > 2) {
        return None;
    }
    p[0].chars().map(digit).try_fold(0, |a, d| Some(a * 10 + d?))
}

/// 自分がキルリーダーになったか。告知のすぐ下には、そのきっかけになった
/// キルの行が並ぶ (ログは上ほど新しい)。告知行かその行に自分の名前があれば自分。
fn own_leader(feed: &[Line], own: &str) -> bool {
    const ROW: f32 = 32.;
    feed.iter()
        .filter(|l| l.text.contains("キルリーダーにな") || l.text.contains("新しいキルリ"))
        .any(|a| {
            feed.iter()
                .filter(|l| (-0.5 * ROW..1.6 * ROW).contains(&(l.y - a.y)))
                .any(|l| similarity(&l.text, own) >= 0.6)
        })
}

/// 0..=1。大文字小文字と紛らわしい文字を無視した編集距離ベース。
pub fn similarity(a: &str, b: &str) -> f32 {
    let f = |s: &str| -> Vec<char> {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .map(|c| match digit(c) {
                Some(d) => char::from_digit(d, 10).unwrap(),
                None => c.to_ascii_lowercase(),
            })
            .collect()
    };
    let (a, b) = (f(a), f(b));
    let m = a.len().max(b.len());
    if a.is_empty() || b.is_empty() {
        return 0.;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut prev = row[0];
        row[0] = i;
        for j in 1..=b.len() {
            let c = (prev + (a[i - 1] != b[j - 1]) as usize).min(row[j] + 1).min(row[j - 1] + 1);
            prev = std::mem::replace(&mut row[j], c);
        }
    }
    1. - row[b.len()] as f32 / m as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    fn l(t: &str) -> Vec<Line> {
        vec![Line { text: t.into(), x: 0., y: 0. }]
    }
    #[test]
    fn parses() {
        assert_eq!(squads(&l("20部隊残存")), Some(Some(20)));
        assert_eq!(squads(&l("2ロ部隊残存")), Some(None));
        assert_eq!(squads(&l("1521部隊残存")), Some(Some(21)));
        assert_eq!(squads(&l("59")), None);
        assert_eq!(kda("5/3/5"), Some(5));
        assert_eq!(kda("12/0/9"), Some(12));
        assert_eq!(kda("K/A/K"), None);
        assert!(is_champion("ÄCHAMPION\\N") && !is_champion("チャンピオン"));
        assert!(similarity("summon_92", "sumrnon_92") > 0.7 && similarity("summon_92", "OKADE") < 0.3);
    }
    #[test]
    fn leader_needs_own_kill_right_below() {
        let f = |v: &[(&str, f32)]| v.iter().map(|(t, y)| Line { text: t.to_string(), x: 0., y: *y }).collect::<Vec<_>>();
        let ann = "がキルで新しいキルリーダーになりました";
        // 実録画で見つかった誤検出 2 例: 古い告知が残っている / 直後に他人がなった
        assert!(!own_leader(&f(&[("summon92", 64.), (ann, 220.)]), "summon_92"));
        assert!(!own_leader(&f(&[(ann, 33.), ("otherPlayer", 65.), ("summon_92", 97.)]), "summon_92"));
        assert!(own_leader(&f(&[(ann, 33.), ("summon92", 64.)]), "summon_92"));
        assert!(!own_leader(&f(&[(ann, 33.)]), ""));
    }
    #[test]
    fn same_notice_counts_once() {
        let mut a = Latch::default();
        assert!(a.hit(0., "SONGYANG", 1.6));
        assert!(!a.hit(0.5, "S0NGYANC", 1.6));
        assert!(!a.hit(1.0, "", 1.6));
        assert!(!a.hit(1.5, "WRAITH", 1.6)); // 1 回だけの違いは OCR の揺れ
        assert!(a.hit(2.0, "WRAITH", 1.6));
        assert!(a.hit(9.0, "WRAITH", 1.6));
    }
    #[test]
    fn layouts_agree_on_16_9() {
        for l in LAYOUTS {
            assert_eq!(place(l, TOP, 1920., 1080.), (1460, 32, 370, 98));
        }
        assert_eq!(place(Layout::Anchored, TOP, 1920., 1200.).1, 32);
        assert_eq!(place(Layout::Anchored, SELF, 1920., 1200.).1, 915 + 120);
        assert_eq!(place(Layout::Anchored, TOP, 2560., 1080.).0, 1460 + 640);
    }
}
