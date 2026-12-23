//! 画面の文字だけからイベントを判定する。ゲームのプロセスには一切触れない。
//!
//! 座標は 1920x1080 基準。文言と位置は実際の画面 (日本語 UI、16:9 は 2023 年の録画、
//! 16:10 はシーズン 31 のスクリーンショット) から採取した。
//!
//! 主な手がかりは、試合が終わるまで残る右上の表示 (字形の照合で読む。counter.rs)。
//! - 「n 部隊残存」: 降下と同時に出る。試合の始まり・終わりと順位
//! - キル数とノック数: 増えたらイベント
//!
//! 中央下の通知「ノックダウン: 〜」「〜を撃破」と右のキルログは OCR で読み、数字が読めないときの補いと、
//! 早く気付くために使う。
use crate::counter;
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

/// 画面のどこに吸着しているか (0 = 左・上、0.5 = 中央、1 = 右・下)
type Pin = (f32, f32);
const TOP_MID: Pin = (0.5, 0.);
const TOP_RIGHT: Pin = (1., 0.);
const CENTER: Pin = (0.5, 0.5);
const BOTTOM_LEFT: Pin = (0., 1.);
const BOTTOM_MID: Pin = (0.5, 1.);

/// (起きた時刻, イベント)。確かめてから出すものは、時刻が少し前になる。
pub type Timed = (f64, Event);

#[derive(Clone, Copy)]
struct Roi {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    /// 読む前の拡大率
    k: f32,
    pin: Pin,
}
const fn roi(x: f32, y: f32, w: f32, h: f32, k: f32, pin: Pin) -> Roi {
    Roi { x, y, w, h, k, pin }
}
/// 通知の高さは字幕などの設定で変わるので、画面の下半分を通して読む。
/// 字幕の行を見分けられるよう、字幕の左端 (約 470) から含める
const NOTE: Roi = roi(440., 540., 1040., 540., 1.5, BOTTOM_MID);
/// 通知は画面の中央揃え。これより左から始まる行は字幕
const NOTE_LEFT: f32 = 620. - 440.;
/// 「与ダメージ: 〜」の左端
const DAMAGE_X: std::ops::Range<f32> = 850. - 440. ..940. - 440.;
const SELF: Roi = roi(60., 905., 370., 62., 1.5, BOTTOM_LEFT);
const SELF_NAME: Roi = roi(160., 955., 280., 44., 1.5, BOTTOM_LEFT);
/// OCR で読むときの「n 部隊残存」
const TOP: Roi = roi(1460., 32., 370., 98., 1.5, TOP_RIGHT);
const SQUADS: Roi = roi(counter::SQUADS.0, counter::SQUADS.1, counter::SQUADS.2, counter::SQUADS.3, counter::SQUADS.4 as f32, TOP_RIGHT);
const COUNT: Roi = roi(counter::REGION.0, counter::REGION.1, counter::REGION.2, counter::REGION.3, counter::REGION.4 as f32, TOP_RIGHT);
const FEED: Roi = roi(1200., 190., 630., 260., 1.5, TOP_RIGHT);
const MID: Roi = roi(380., 380., 1160., 260., 1., CENTER);
const LOW: Roi = roi(700., 880., 520., 160., 1., BOTTOM_MID);
/// 結果画面の見出し。順位の帯は 2023 年が y = 157、シーズン 31 が y = 192
const HEAD: Roi = roi(0., 0., 1920., 238., 1., TOP_MID);
const NAMES: Roi = roi(100., 270., 1720., 70., 1., TOP_MID);
const CARD: Roi = roi(100., 375., 1720., 75., 1., TOP_MID);

/// 16:9 以外で HUD がどう置かれるか。残り部隊数が読めた配置に固定する。
#[derive(Clone, Copy, PartialEq, Debug)]
enum Layout {
    /// 画面の四辺・中央に吸着 (Roi::pin)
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
        Layout::Anchored => (r.x * s + (w - 1920. * s) * r.pin.0, r.y * s + (h - 1080. * s) * r.pin.1, r.w * s, r.h * s),
    };
    let x = x.clamp(0., w - 2.) as u32;
    let y = y.clamp(0., h - 2.) as u32;
    (x, y, (rw as u32).clamp(1, w as u32 - x), (rh as u32).clamp(1, h as u32 - y))
}

/// 吸着先が確かめられていない領域は、ありうる置き方をすべて含む範囲を読む。
fn cover(r: Roi, w: f32, h: f32) -> (u32, u32, u32, u32) {
    let (a, b) = (place(Layout::Anchored, r, w, h), place(Layout::Boxed, r, w, h));
    let (x, y) = (a.0.min(b.0), a.1.min(b.1));
    (x, y, (a.0 + a.2).max(b.0 + b.2) - x, (a.1 + a.3).max(b.1 + b.3) - y)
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
    /// 別名に見えた (読み, 回数)。OCR の揺れと区別するため、同じ別名が続いたときだけ信じる
    other: (String, u32),
}
impl Latch {
    /// 通知が見えたとき呼ぶ。新しい通知なら true。
    fn hit(&mut self, t: f64, name: &str, gap: f64) -> bool {
        let fresh = self.last.map_or(true, |l| t - l > gap);
        self.last = Some(t);
        if fresh {
            self.name = name.into();
            self.other = Default::default();
            return true;
        }
        let long = |s: &str| s.chars().count() >= 3;
        if long(name) && long(&self.name) && similarity(name, &self.name) < 0.25 {
            let same = similarity(name, &self.other.0) >= 0.5;
            self.other = (name.into(), if same { self.other.1 + 1 } else { 1 });
            if self.other.1 >= 2 {
                self.name = name.into();
                self.other = Default::default();
                return true;
            }
        } else if long(name) {
            self.other = Default::default();
            if !long(&self.name) {
                self.name = name.into();
            }
        }
        false
    }
}

/// 自分のキル (またはノック) を数える。中央下の通知と右上の数字を突き合わせる。
///
/// 数字が増えればその時点でキル。通知だけのときは数字が増えるのを待ち、数字が読めているのに
/// 増えなければ捨てる (味方のキルの字幕やアシストを読み違えたもの)。数字が読めない環境では通知を信じる。
/// 数字の欄は自分のキルもアシストも 0 の間は出ない。右上の他の表示があるのに欄がなければ 0 のまま。
#[derive(Default)]
struct Tally {
    /// イベントにしたキル数
    fired: u32,
    /// 通知が出て、数字の確認を待っているもの
    wait: Vec<f64>,
    /// 数字が先に増えて、まだ通知と突き合わせていない分 (個数, 時刻)
    ahead: (u32, f64),
    /// 確認中の数字 (値, 続けて読めた回数, 最初に読めた時刻)
    read: (u32, u32, f64),
    /// 最後に数字が読めた時刻
    seen: f64,
    /// 試合中に最初に読めた数字を受け取ったか
    based: bool,
    since: f64,
    /// この環境で数字を読めるとみなすか (試合をまたいで引き継ぐ)
    works: bool,
    /// 数字を一度も読めないまま捨てた通知の数。続くなら、画面が変わって読めなくなったとみなす
    lost: u32,
}
/// 数字は通知とほぼ同時に変わる。読み損ねも見込んで待つ時間
const CONFIRM: f64 = 3.;
/// マップを開くなどで右上が隠れているときに、待つ上限
const CONFIRM_MAX: f64 = 6.;
impl Tally {
    fn new(t: f64, works: bool) -> Self {
        Self { since: t, seen: -1e9, works, ..Default::default() }
    }
    /// 「〜を撃破」が出た。
    fn note(&mut self, t: f64) {
        if self.ahead.0 > 0 && t - self.ahead.1 < 5. {
            self.ahead.0 -= 1; // 数字で先に数えた分
        } else {
            self.wait.push(t);
        }
    }
    /// 右上のキル数が k と読めた。
    fn counter(&mut self, t: f64, k: u32, out: &mut Vec<f64>) {
        self.seen = t;
        self.works = true;
        self.lost = 0;
        self.read = if self.read.0 == k { (k, self.read.1 + 1, self.read.2) } else { (k, 1, t) };
        // 通知も出ていれば 1 回で信じる
        if self.read.1 < 2 && !(k == self.fired + 1 && !self.wait.is_empty()) {
            return;
        }
        if !std::mem::replace(&mut self.based, true) && t - self.since < 5. {
            // 試合の途中から見始めた。それまでのキルはイベントにしない
            self.fired = self.fired.max(k);
            return;
        }
        if k > self.fired {
            // 1 度に大きく増えるのは誤読を疑い、長めに確かめる
            if k - self.fired > 3 && self.read.1 < 8 {
                return;
            }
            let n = k - self.fired;
            let known = self.wait.len().min(n as usize);
            out.extend(self.wait.drain(..known));
            if known == 0 {
                out.push(self.read.2);
            }
            self.ahead = (n - known as u32, t);
            self.fired = k;
        } else if k < self.fired && self.read.1 >= 8 {
            self.fired = k; // 数字が読めない間に通知で数えすぎた
        }
    }
    /// 待ち終わった通知を片付ける。hud = 右上の表示はあるのに、この数字の欄がないのを最後に見た時刻
    fn settle(&mut self, t: f64, hud: f64, out: &mut Vec<f64>) {
        let (seen, works) = (self.seen, self.works);
        let mut keep = vec![];
        for w in std::mem::take(&mut self.wait) {
            if t - w < CONFIRM {
                keep.push(w);
            } else if seen >= w + 1. {
                // 増えていない。自分のキルではなかった
            } else if works && hud >= w + 1. && (seen > 0. || self.lost < 1) {
                self.lost += (seen < 0.) as u32; // 欄がない = 0 のまま
            } else if works && t - w < CONFIRM_MAX {
                keep.push(w);
            } else {
                self.fired += 1;
                out.push(w);
            }
        }
        self.wait = keep;
    }
}

/// キルログに自分の名前の行が増えたかを見る。
#[derive(Default)]
struct Rows {
    /// 確定した行数と、確認中の (行数, 回数)
    now: usize,
    try_: (usize, u32),
}
impl Rows {
    fn step(&mut self, n: usize) -> bool {
        self.try_ = if self.try_.0 == n { (n, self.try_.1 + 1) } else { (n, 1) };
        if self.try_.1 < 2 {
            return false;
        }
        let more = n > self.now;
        self.now = n;
        more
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
    /// 今の試合の残り部隊数を最初に読めた時刻。降下船にいる間は出ず、自分が飛び降りると出る
    first_top: f64,
    kills: u32,
    tally: Tally,
    knocks: Tally,
    /// 右上の表示はあるのに、キル・ノックの欄がないのを最後に見た時刻
    blank: [f64; 2],
    knock: Latch,
    kill: Latch,
    bleed: Latch,
    leader: Latch,
    last_kill: f64,
    /// 最後に自分のノック・キルを見た時刻
    last_hit: f64,
    /// キルログの自分の行 (倒した側, 倒された側)
    rows: [Rows; 2],
    /// キルログだけに出たノック。通知が遅れて読めるのを少し待つ
    owed: Option<f64>,
    /// ダウンした時刻
    down: f64,
    /// 左下が他人の名前だった回数 (観戦に移った)
    foreign: u32,
    names: Vec<(String, u32)>,
    respawn_hits: u32,
    result: Option<ResultScreen>,
    /// 倒されたあとの画面 (戦闘データなど) を最後に見た時刻
    recap: f64,
    pending: Vec<Timed>,
    /// 通知らしいのに文面が合わなかった行。ゲームの更新で文面が変わったときの手がかり
    pub unknown: Vec<String>,
    odd: Vec<String>,
    /// 診断ログ (領域名, 文字)
    pub trace: Option<Box<dyn FnMut(&str, &str) + Send>>,
}

struct ResultScreen {
    since: f64,
    kills: Vec<u32>,
    /// 画面に書かれた順位と、続けて読めた回数
    rank: Option<(u32, u32)>,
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
            first_top: -1e9,
            kills: 0,
            tally: Tally::default(),
            knocks: Tally::default(),
            blank: [-1e9; 2],
            knock: Latch::default(),
            kill: Latch::default(),
            bleed: Latch::default(),
            leader: Latch::default(),
            last_kill: -1e9,
            last_hit: -1e9,
            rows: Default::default(),
            owed: None,
            down: -1e9,
            foreign: 0,
            names: vec![],
            respawn_hits: 0,
            result: None,
            recap: -1e9,
            pending: vec![],
            unknown: vec![],
            odd: vec![],
            trace: None,
        })
    }
    pub fn in_match(&self) -> bool {
        self.phase != Phase::Out
    }
    pub fn kills(&self) -> u32 {
        self.kills
    }

    fn read(&mut self, s: &mut dyn Screen, l: Layout, tag: &str, r: Roi, latin: bool) -> Result<Vec<Line>> {
        let (w, h) = s.size();
        self.read_at(s, tag, place(l, r, w as f32, h as f32), r.k, latin)
    }
    /// 吸着先がはっきりしない領域を、広めに読む。
    fn read_wide(&mut self, s: &mut dyn Screen, tag: &str, r: Roi) -> Result<Vec<Line>> {
        let (w, h) = s.size();
        self.read_at(s, tag, cover(r, w as f32, h as f32), r.k, false)
    }
    fn read_at(&mut self, s: &mut dyn Screen, tag: &str, at: (u32, u32, u32, u32), k: f32, latin: bool) -> Result<Vec<Line>> {
        let (mut img, dw, dh) = zoom(s, at, k)?;
        lift(&mut img, dw as usize, dh as usize);
        let o = if latin { self.en.as_ref().unwrap_or(&self.ja) } else { &self.ja };
        let mut lines = o.read_gray(&img, dw, dh)?;
        for l in &mut lines {
            (l.x, l.y) = (l.x / k, l.y / k); // 1080p 換算
        }
        if let Some(t) = &mut self.trace {
            t(tag, &lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" | "));
        }
        Ok(lines)
    }

    /// 0.5 秒ごとに呼ぶ。t は単調増加の秒。
    pub fn step(&mut self, t: f64, s: &mut dyn Screen) -> Result<Vec<Timed>> {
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

    fn scan(&mut self, t: f64, s: &mut dyn Screen, ev: &mut Vec<Timed>) -> Result<()> {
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
        let mut top = false;
        {
            let (at, k) = (place(l, SQUADS, w as f32, h as f32), SQUADS.k);
            let (g, gw, gh) = zoom(s, at, k)?;
            let mut found = counter::squads(&g, gw, gh);
            if found.is_some() {
                // 同じ字形の数字も読めるはず
                (self.tally.works, self.knocks.works) = (true, true);
            } else if self.tick % 4 == 0 && (self.phase == Phase::Out || missing) {
                found = squads(&self.read(s, l, "top", TOP, false)?);
            }
            if let Some(t) = &mut self.trace {
                t("squad", &found.map_or(String::new(), |n| format!("{n:?}")));
            }
            if let Some(n) = found {
                top = true;
                self.layout = Some(l);
                self.top_seen = t;
                if self.top_hits == 0 {
                    self.first_top = t;
                }
                self.top_hits += 1;
                if let Some(n) = n {
                    if self.count_squads(n) && self.phase != Phase::Out {
                        // 部隊数が増えた = 結果画面を見ずに次の試合へ入った
                        self.finish(t, ev);
                    }
                }
                if self.phase == Phase::Out && self.top_hits >= 2 {
                    self.start(t);
                    ev.push((self.first_top, Event::MatchStart));
                    self.squads = n;
                    self.squad_try = (0, 0);
                }
            } else {
                if t - self.top_seen > 2.5 {
                    self.top_hits = 0;
                }
                self.try_layout += 1;
            }
        }

        // --- 中央下の通知
        if self.phase == Phase::Alive {
            let lines = self.read(s, l, "note", NOTE, false)?;
            let hud = t - self.top_seen < 1.2;
            for (x, text) in centered(&lines) {
                // 「与ダメージ: 〜」はノックの通知のすぐ下にだけ出る。HUD のない画面の成績表は除く
                let damage = hud && DAMAGE_X.contains(&x) && text.contains("与タメ");
                let Some((n, name)) = notice(&text).or(damage.then_some((Notice::Knock, ""))) else {
                    self.note_odd(&text);
                    continue;
                };
                match n {
                    Notice::Knock if self.knock.hit(t, name, 1.6) => {
                        self.last_hit = t;
                        self.owed = None;
                        self.knocks.note(t);
                    }
                    Notice::Kill if self.kill.hit(t, name, 1.6) => {
                        self.last_hit = t;
                        self.owed = None;
                        self.tally.note(t);
                    }
                    Notice::Assist => self.owed = None,
                    _ => {}
                }
            }
        }

        if self.phase == Phase::Alive {
            self.alive(t, s, l, top, ev)?;
        }
        let (mut kills, mut knocks) = (vec![], vec![]);
        self.tally.settle(t, self.blank[0], &mut kills);
        self.knocks.settle(t, self.blank[1], &mut knocks);
        self.knocked(t, knocks, ev);
        self.killed(t, kills, ev);

        // --- HUD が消えた: 勝利 / 死亡 / 結果
        if self.phase != Phase::Out && !top && t - self.top_seen > 0.9 {
            if self.phase != Phase::Won {
                let r = roi(counter::EMBLEM.0, counter::EMBLEM.1, counter::EMBLEM.2, counter::EMBLEM.3, counter::EMBLEM.4 as f32, BOTTOM_MID);
                let (g, gw, gh) = zoom(s, cover(r, w as f32, h as f32), r.k)?;
                let mut hit = counter::champion(&g, gw, gh);
                for (tag, r) in [("mid", MID), ("low", LOW)] {
                    hit |= self.read_wide(s, tag, r)?.iter().any(|l| is_champion(&l.text));
                }
                if hit {
                    self.phase = Phase::Won;
                    ev.push((t, Event::Champion));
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
                    self.rows = Default::default();
                    (self.owed, self.foreign, self.down) = (None, 0, -1e9);
                }
            } else {
                self.respawn_hits = 0;
            }
        }

        // 倒されたあとに HUD ごと消えたら全滅。生きているうちは、マップなどで隠れているだけかもしれない
        let fell = self.phase == Phase::Dead || (self.phase == Phase::Alive && self.top_seen - self.down < 40.);
        let over = if self.phase == Phase::Won || !fell { 45. } else { 15. };
        if self.phase != Phase::Out && t - self.top_seen.max(self.recap) > over {
            self.finish(t, ev);
        }
        Ok(())
    }

    fn note_odd(&mut self, t: &str) {
        let near = ["ノック", "タウン", "撃破", "キル"].iter().any(|p| t.contains(p));
        if near && !t.contains([':', '：']) && self.odd.len() < 20 && self.odd.iter().all(|o| similarity(o, t) < 0.6) {
            self.odd.push(t.into());
            self.unknown.push(t.into());
        }
    }

    /// 自分が生きている間の判定。
    fn alive(&mut self, t: f64, s: &mut dyn Screen, l: Layout, top: bool, ev: &mut Vec<Timed>) -> Result<()> {
        let lines = self.read(s, l, "self", SELF, false)?;
        // 赤い点滅で途切れるので、間隔を長めに取って同じダウンとみなす
        if lines.iter().any(|l| l.text.contains("出血")) && self.bleed.hit(t, "", 15.) && t - self.down > 15. {
            self.down = t;
            ev.push((t, Event::Knocked));
        }

        // --- 右上のキル数とノック数
        let (w, h) = s.size();
        let (g, gw, gh) = zoom(s, place(l, COUNT, w as f32, h as f32), COUNT.k)?;
        let n = counter::read(&g, gw, gh);
        if let Some(t) = &mut self.trace {
            t("count", &format!("{:?} {:?}", n.kills, n.knocks));
        }
        if top && n.kills.is_none() {
            self.blank[0] = t;
            if n.knocks.is_none() {
                self.blank[1] = t;
            }
        }
        let k = (n.kills.map(|k| k.0), n.knocks);
        let more = k.0.map_or(false, |k| k > self.tally.fired) || k.1.map_or(false, |k| k > self.knocks.fired);
        // 観戦に移ると味方の数字になる。増えたときは、自分の名前のままかを確かめてから数える
        if !more || !self.watching(s, l)? {
            let (mut kills, mut knocks) = (vec![], vec![]);
            if let Some(k) = k.1 {
                self.knocks.counter(t, k, &mut knocks);
            }
            if let Some(k) = k.0 {
                self.tally.counter(t, k, &mut kills);
            }
            self.knocked(t, knocks, ev);
            self.killed(t, kills, ev);
        }

        // --- 左下の名前: 自分の名前を覚え、他人に変わったら観戦 = 倒された
        if self.tick % 12 == 0 {
            self.vote_name(s, l)?;
        }
        if top && self.tick % 2 == 0 {
            self.foreign = if self.watching(s, l)? { self.foreign + 1 } else { 0 };
            if self.foreign >= 4 {
                self.die(t, ev);
                return Ok(());
            }
        }

        // --- キルログ
        let own = self.own_name();
        if self.tick % 2 == 1 && own.chars().count() >= 4 {
            let lines = self.read(s, l, "feed", FEED, true)?;
            let mut n = [0; 2];
            for (_, r) in join_rows(&lines) {
                match own_side(&r, &own) {
                    Some(Side::Left) => n[0] += 1,
                    Some(Side::Right) => n[1] += 1,
                    None => {}
                }
            }
            if self.rows[0].step(n[0]) && t - self.last_hit > 8. && self.knocks.seen < 0. {
                self.owed = Some(t);
            }
            if self.rows[1].step(n[1]) {
                if t - self.down > 120. {
                    self.down = t;
                    ev.push((t, Event::Knocked));
                } else if t - self.down > 4. {
                    self.die(t, ev);
                    return Ok(());
                }
            }
        }
        if self.owed.map_or(false, |o| t - o >= 1.5) {
            self.owed = None;
            self.last_hit = t;
            ev.push((t, Event::Knock));
        }

        // 新キルリーダーの告知。直前に自分がキルしていれば自分
        if t - self.last_kill < 6. {
            let lines = self.read(s, l, "lead", FEED, false)?;
            if own_leader(&lines, &own) && self.leader.hit(t, "", 12.) {
                ev.push((t, Event::KillLeader));
            }
        }
        Ok(())
    }

    /// 左下が自分以外の名前か。自分の名前がまだ固まっていないときは false。
    fn watching(&mut self, s: &mut dyn Screen, l: Layout) -> Result<bool> {
        let Some((own, _)) = self.names.iter().filter(|n| n.1 >= 3).max_by_key(|n| n.1).cloned() else {
            return Ok(false);
        };
        let now = self.read_name(s, l)?;
        Ok(now.chars().count() >= 3 && similarity(&now, &own) < 0.35)
    }

    fn knocked(&mut self, t: f64, at: Vec<f64>, ev: &mut Vec<Timed>) {
        if !at.is_empty() {
            self.last_hit = t;
            self.owed = None;
        }
        ev.extend(at.into_iter().map(|w| (w, Event::Knock)));
    }
    fn killed(&mut self, t: f64, at: Vec<f64>, ev: &mut Vec<Timed>) {
        if !at.is_empty() {
            (self.last_hit, self.last_kill) = (t, t);
            self.owed = None;
        }
        ev.extend(at.into_iter().map(|w| (w, Event::Kill)));
        self.kills = self.tally.fired;
    }

    fn die(&mut self, t: f64, ev: &mut Vec<Timed>) {
        self.phase = Phase::Dead;
        self.respawn_hits = 0;
        self.foreign = 0;
        // 全滅して結果画面で気付いたときは、HUD が消えた時点
        ev.push((if t - self.top_seen > 1.6 { self.top_seen } else { t }, Event::Killed));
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

    fn check_result(&mut self, t: f64, s: &mut dyn Screen, ev: &mut Vec<Timed>) -> Result<()> {
        let (w, h) = s.size();
        let r = roi(counter::PLACE.0, counter::PLACE.1, counter::PLACE.2, counter::PLACE.3, counter::PLACE.4 as f32, TOP_MID);
        let (g, gw, gh) = zoom(s, cover(r, w as f32, h as f32), r.k)?;
        let place = counter::placement(&g, gw, gh);
        let head = self.read_wide(s, "head", HEAD)?;
        let has = |p: &str| head.iter().any(|l| l.text.contains(p));
        // キルログにも「部隊全滅」と出るので、右寄りのものは除く
        let wiped = head.iter().any(|l| l.text.contains("全滅") && l.x < 1300.);
        let result = place.is_some() || wiped || has("順位") || has("合計キル") || (has("チャンピオン") && (has("リザルト") || has("リサルト")));
        if result || has("戦闘デ") || has("戦闘テ") {
            self.recap = t;
            if !result {
                if self.phase == Phase::Alive {
                    self.die(t, ev);
                }
                return Ok(());
            }
            let rank = place.flatten().or_else(|| rank(&head));
            let since = self.result.get_or_insert(ResultScreen { since: t, kills: vec![], rank: None }).since;
            // 見出しより遅れて出るので、読めるまで何度か見る
            let r = self.result.as_mut().unwrap();
            r.rank = match (rank, r.rank) {
                (Some(n), Some((m, k))) if n == m => Some((n, k + 1)),
                (Some(n), _) => Some((n, 1)),
                (None, old) => old,
            };
            let sure = r.rank.filter(|r| r.1 >= 2).map(|r| r.0);
            if self.phase == Phase::Alive {
                if has("チャンピオン") || sure == Some(1) {
                    self.phase = Phase::Won;
                    ev.push((self.top_seen, Event::Champion));
                } else if wiped || sure.is_some() || t - since > 5. {
                    self.die(t, ev);
                }
            }
            // 右上の数字が読めていれば、結果画面のキル数は要らない
            if self.tally.seen < 0. {
                // メニュー類は 16:9 領域に収まるとは限らないので両方試す
                for l in [Layout::Anchored, Layout::Boxed] {
                    if let Some(k) = self.own_kills(s, l)? {
                        self.result.as_mut().unwrap().kills.push(k);
                        break;
                    }
                }
            }
            let r = self.result.as_ref().unwrap();
            if (sure.is_some() && (r.kills.len() >= 3 || self.tally.seen > 0. || t - since > 5.)) || t - since > 9. {
                self.finish(t, ev);
            }
            return Ok(());
        }
        // 結果画面を閉じた
        if self.result.as_ref().map_or(false, |r| t - r.since > 2.) {
            self.finish(t, ev);
        }
        Ok(())
    }

    fn own_kills(&mut self, s: &mut dyn Screen, l: Layout) -> Result<Option<u32>> {
        let own = self.own_name();
        let names = self.read(s, l, "names", NAMES, true)?;
        let cards = self.read(s, l, "card", CARD, true)?;
        let Some((x, sim)) = names
            .iter()
            .map(|n| (n.x, similarity(bare_name(&n.text), &own)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
        else {
            return Ok(None);
        };
        if own.is_empty() || sim < 0.6 {
            return Ok(None);
        }
        Ok(cards
            .iter()
            .filter(|c| (c.x - x).abs() < 75.)
            .find_map(|c| kda(&c.text)))
    }

    fn read_name(&mut self, s: &mut dyn Screen, l: Layout) -> Result<String> {
        let v = self.read(s, l, "name", SELF_NAME, true)?;
        Ok(v.iter().map(|l| bare_name(&l.text)).max_by_key(|t| t.len()).unwrap_or_default().into())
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

    fn start(&mut self, t: f64) {
        self.phase = Phase::Alive;
        self.kills = 0;
        // ロビーに戻らず次へ進んでも、前の試合の名前と数字を引きずらない
        self.tally = Tally { lost: self.tally.lost, ..Tally::new(t, self.tally.works) };
        self.knocks = Tally { lost: self.knocks.lost, ..Tally::new(t, self.knocks.works) };
        self.blank = [-1e9; 2];
        self.names.clear();
        self.odd.clear();
        self.rows = Default::default();
        self.owed = None;
        (self.last_kill, self.last_hit, self.down) = (-1e9, -1e9, -1e9);
        self.foreign = 0;
        self.bleed = Latch::default();
        self.leader = Latch::default();
        self.result = None;
        self.respawn_hits = 0;
    }

    fn finish(&mut self, t: f64, ev: &mut Vec<Timed>) {
        // 確認待ちのまま試合が終わったキル
        let (mut kills, mut knocks) = (vec![], vec![]);
        self.tally.settle(t + CONFIRM_MAX, self.blank[0], &mut kills);
        self.knocks.settle(t + CONFIRM_MAX, self.blank[1], &mut knocks);
        self.knocked(t, knocks, ev);
        self.killed(t, kills, ev);
        let r = self.result.take();
        let placement = if self.phase == Phase::Won {
            Some(1)
        } else {
            // 結果画面の順位。見えなければ最後に読めた残り部隊数で、これより下の順位にはならない
            let written = r.as_ref().and_then(|r| r.rank).map(|r| r.0);
            // 残り部隊数とかけ離れた読みは誤読
            written.filter(|n| self.squads.map_or(true, |s| s.abs_diff(*n) <= 2)).or(self.squads)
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
        self.recap = -1e9;
        // 全滅・勝利の瞬間は、HUD が消えたとき
        ev.push((self.top_seen.min(t), Event::MatchEnd { placement, kills }));
    }
}

/// 切り抜いて、解像度によらず 1080p 換算の k 倍の大きさに揃える。
fn zoom(s: &mut dyn Screen, (x, y, rw, rh): (u32, u32, u32, u32), k: f32) -> Result<(Vec<u8>, u32, u32)> {
    let (w, h) = s.size();
    let g = s.gray(x, y, rw, rh)?;
    let base = (w as f32 / 1920.).min(h as f32 / 1080.);
    let k = k / base;
    let (dw, dh) = (((rw as f32 * k).round() as u32).max(1), ((rh as f32 * k).round() as u32).max(1));
    Ok((resize(&g, rw, rh, dw, dh), dw, dh))
}

/// 白い文字だけを残し、白地に黒い文字にする。まわりより明るい細い線を文字とみなす。
///
/// Windows の OCR は、ゲーム画面の模様に重なった文字をそのままではほとんど読めない。
/// 作り物の画面で比べると、これを通すだけで通知がどの条件でも読めるようになり、時間も短くなった。
fn lift(g: &mut [u8], w: usize, h: usize) {
    const R: usize = 14;
    // まわりの平均。横・縦の順に、足し引きしながらずらす
    let mut across = vec![0u16; w * h];
    for (row, out) in g.chunks_exact(w).zip(across.chunks_exact_mut(w)) {
        let mut sum: u32 = row[..R.min(w)].iter().map(|p| *p as u32).sum();
        for i in 0..w {
            if i + R < w {
                sum += row[i + R] as u32;
            }
            if i > R {
                sum -= row[i - R - 1] as u32;
            }
            let n = (i + R).min(w - 1) - i.saturating_sub(R) + 1;
            out[i] = (sum * 16 / n as u32) as u16;
        }
    }
    let mut sum: Vec<u32> = vec![0; w];
    for y in 0..R.min(h) {
        sum.iter_mut().zip(&across[y * w..][..w]).for_each(|(s, p)| *s += *p as u32);
    }
    for y in 0..h {
        if y + R < h {
            sum.iter_mut().zip(&across[(y + R) * w..][..w]).for_each(|(s, p)| *s += *p as u32);
        }
        if y > R {
            sum.iter_mut().zip(&across[(y - R - 1) * w..][..w]).for_each(|(s, p)| *s -= *p as u32);
        }
        let n = ((y + R).min(h - 1) - y.saturating_sub(R) + 1) as u32 * 16;
        for (p, s) in g[y * w..][..w].iter_mut().zip(&sum) {
            let back = (s / n).max(110) as i32;
            *p = 255 - ((*p as i32 - back - 12) * 3).clamp(0, 255) as u8;
        }
    }
}

/// 濁点・半濁点を落とす。OCR は「ダ」と「タ」、「ジ」と「シ」をよく取り違える。
fn plain(t: &str) -> String {
    t.chars()
        .map(|c| match c {
            'ガ'..='ヂ' | 'が'..='ぢ' if c as u32 % 2 == (if c >= 'ガ' { 'ガ' } else { 'が' }) as u32 % 2 => char::from_u32(c as u32 - 1).unwrap(),
            'ヅ' | 'デ' | 'ド' | 'づ' | 'で' | 'ど' => char::from_u32(c as u32 - 1).unwrap(),
            'バ' | 'パ' => 'ハ',
            _ => c,
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Notice {
    Knock,
    Kill,
    Assist,
}

/// 中央下の通知の種類と相手の名前。
///
/// 文面はシーズンで変わる。相手の名前は暗い赤で読めないことが多いので、白い文字だけで決める。
/// - シーズン 31: 「ノックダウン: 〜 +150」「〜を撃破」「アシスト、〜を撃破」
/// - 2023 年: 「〜をノックダウン」「〜を撃破」「〜の撃破をアシスト」
///
/// t は plain() を通したもの。
fn notice(t: &str) -> Option<(Notice, &str)> {
    // 字幕は「名前: 台詞」。通知の文言より前にコロンがあれば字幕
    let line = |i: usize| !t[..i].contains([':', '：', ';', '；']);
    if t.contains("アシス") || t.contains("シスト") || t.contains("の撃破") {
        return Some((Notice::Assist, ""));
    }
    if let Some(i) = t.find("ノックタウン").filter(|i| line(*i)) {
        let rest = &t[i + "ノックタウン".len()..];
        // 「ノックタウンシールド」「ノックタウン時」「ノックタウンした」ではない
        if !rest.starts_with(['シ', '時', '中', '状', 'さ', 'し', 'す', 'の', 'を', 'て', 'は', 'か', 'に', '回', '数']) {
            // 後ろの「+150」は進化ポイント
            let name = rest.split('+').next().unwrap_or("").trim_start_matches(|c: char| !c.is_alphanumeric());
            return Some((Notice::Knock, if name.is_empty() { t[..i].trim_end_matches('を') } else { name }));
        }
        return None;
    }
    if let Some(i) = t.find("をノック").filter(|i| line(*i)) {
        return Some((Notice::Knock, &t[..i]));
    }
    if let Some(i) = t.find("を撃破").filter(|i| line(*i)) {
        return Some((Notice::Kill, &t[..i]));
    }
    // 「を」だけ読み違えた場合
    let h = t.strip_suffix("撃破").filter(|h| line(h.len()) && h.chars().count() >= 3)?;
    let i = h.char_indices().next_back()?.0;
    Some((Notice::Kill, &t[..i]))
}

/// 画面の中央に揃った行を、上から (左端, 文字) で返す。
/// 字幕は左端が揃っているので、2 行目以降で「名前:」がなくても除ける。
fn centered(lines: &[Line]) -> Vec<(f32, String)> {
    join_rows(lines).into_iter().filter(|r| r.0 >= NOTE_LEFT).map(|(x, t)| (x, plain(&t))).collect()
}

/// 先頭のクラブ名 "[ABCD]" を外す。キルログには付かないため。
fn bare_name(t: &str) -> &str {
    match t.char_indices().take(9).find(|c| matches!(c.1, ']' | '］' | '】')) {
        Some((i, c)) => &t[i + c.len_utf8()..],
        None => t,
    }
}

/// 同じ高さの断片を左から順につなぐ。
fn join_rows(lines: &[Line]) -> Vec<(f32, String)> {
    let mut v: Vec<&Line> = lines.iter().collect();
    v.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut rows: Vec<(f32, Vec<&Line>)> = vec![];
    for l in v {
        match rows.last_mut() {
            Some(r) if l.y - r.0 < 14. => r.1.push(l),
            _ => rows.push((l.y, vec![l])),
        }
    }
    rows.into_iter()
        .map(|(_, mut r)| {
            r.sort_by(|a, b| a.x.total_cmp(&b.x));
            (r[0].x, r.iter().map(|l| l.text.as_str()).collect())
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Side {
    Left,
    Right,
}

/// キルログの行で、自分が倒した側 (左) か倒された側 (右) か。
fn own_side(row: &str, own: &str) -> Option<Side> {
    if row.contains([':', '：']) {
        return None; // チャット
    }
    let f = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<Vec<_>>();
    let (r, o) = (f(row), f(own));
    if o.len() < 4 || r.len() < o.len() + 2 {
        return None;
    }
    let own: String = o.iter().collect();
    // m が rn に化けるなど、長さは 1 文字ずれることがある
    let (sim, i, n) = (o.len() - 1..=o.len() + 1)
        .flat_map(|n| (0..=r.len().saturating_sub(n)).map(move |i| (i, n)))
        .filter(|(i, n)| i + n <= r.len())
        .map(|(i, n)| (similarity(&r[i..i + n].iter().collect::<String>(), &own), i, n))
        .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))?;
    if sim < 0.75 {
        return None;
    }
    // 左には階級のアイコン、右には「+18 RP」が付くことがある
    let tail = r.len() - i - n;
    if i <= 3 && tail >= 2 {
        Some(Side::Left)
    } else if i >= 3 && tail <= 6 {
        Some(Side::Right)
    } else {
        None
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

/// 結果画面の「部隊の順位 6位」。数字だけ別の行に切れることもある。
fn rank(head: &[Line]) -> Option<u32> {
    let ok = |n: &u32| (1..=30).contains(n);
    // 「位」は「イ並」などに割れやすいので、「順位」の後ろの数字でも決める
    let after = head.iter().find_map(|l| {
        let t = l.text.split("順位").nth(1)?;
        t.chars().map_while(|c| c.to_digit(10)).fold(None, |a: Option<u32>, d| Some(a.unwrap_or(0).min(99) * 10 + d)).filter(ok)
    });
    after.or_else(|| {
        head.iter().map(|l| l.text.clone()).chain(join_rows(head).into_iter().map(|r| r.1)).find_map(|t| {
            t.match_indices('位').find_map(|(i, _)| {
                let d: String = t[..i].chars().rev().map_while(|c| digit(c).and_then(|d| char::from_digit(d, 10))).collect();
                let n: u32 = d.chars().rev().collect::<String>().parse().ok()?;
                Some(n).filter(ok)
            })
        })
    })
}

fn is_champion(t: &str) -> bool {
    let u: String = t.to_uppercase().chars().filter(|c| c.is_ascii_alphabetic()).collect();
    ["AMPION", "CHAMPIO"].iter().any(|p| u.contains(p))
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
        .filter(|l| plain(&l.text).contains("キルリーターにな") || l.text.contains("新しいキルリ"))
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
        assert_eq!(rank(&l("部隊の順位6位")), Some(6));
        assert_eq!(rank(&l("部隊の順位12位部隊の合計キル4")), Some(12));
        assert_eq!(rank(&l("部隊。順位4イ並")), Some(4));
        assert_eq!(rank(&l("部隊の順位")), None);
        assert_eq!(plain("ノックダウン与ダメージが行づパでポ"), "ノックタウン与タメーシか行つハてポ");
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
    fn lift_keeps_only_thin_bright_strokes() {
        let (w, h) = (90usize, 60usize);
        // 明るさの違う 2 つの面に、細い縦線を 1 本ずつ
        let mut g: Vec<u8> = (0..w * h).map(|i| if i % w < 45 { 40 } else { 180 }).collect();
        for y in 10..50 {
            g[y * w + 20] = 250;
            g[y * w + 70] = 250;
        }
        lift(&mut g, w, h);
        assert!(g[30 * w + 20] < 30 && g[30 * w + 70] < 150);
        assert!(g[30 * w + 10] == 255 && g[30 * w + 80] == 255 && g[5 * w + 20] == 255);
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
        assert_eq!(place(Layout::Anchored, SELF, 1920., 1200.).1, 905 + 120);
        assert_eq!(place(Layout::Anchored, TOP, 2560., 1080.).0, 1460 + 640);
    }
    #[test]
    fn notice_region_holds_the_real_line_at_16_10() {
        // 1920x1200 の実画面で「アシスト、〜を撃破」は y = 829..851
        let (_, y, _, h) = place(Layout::Anchored, NOTE, 1920., 1200.);
        assert!(y + 40 < 829 && 851 + 40 < y + h, "{y} {h}");
        // 下半分を見る
        assert!(y <= 1200 * 56 / 100 && y + h == 1200);
    }
    #[test]
    fn notices() {
        for (t, name) in [
            ("ノックダウン:RAVEN+150", "RAVEN"), // シーズン 31
            ("ノックダウン：RAVEN", "RAVEN"),
            ("ノックダウン:", ""),
            ("ノックダウン:+150", ""),
            ("ノックダウンRAVEN", "RAVEN"),
            ("RAVENをノックダウン", "RAVEN"), // 2023 年
            ("をノックダウン", ""),
            ("RAVENをノックタウン", "RAVEN"),
        ] {
            assert_eq!(notice(&plain(t)), Some((Notice::Knock, name)), "{t}");
        }
        assert_eq!(notice("RAVENを撃破"), Some((Notice::Kill, "RAVEN")));
        assert_eq!(notice("を撃破"), Some((Notice::Kill, "")));
        assert_eq!(notice("RAVENぞ撃破"), Some((Notice::Kill, "RAVEN")));
        for t in ["アシスト、RAVENを撃破", "RAVENの撃破をアシスト", "アシス卜、RAVENを撃破"] {
            assert_eq!(notice(&plain(t)).unwrap().0, Notice::Assist, "{t}");
        }
        for t in [
            "レイス:敵をノックダウンした",
            "レイス:ノックダウン、1人",
            "コースティック:被験者を撃破",
            "コースティック:1人仕留めた。",
            "上級のノックダウンシールドを装備中",
            "ノックダウン時、一定方向からのダメージを防ぐ",
            "ノックダウンシールド",
            "撃破",
            "与ダメージ146",
        ] {
            assert_eq!(notice(&plain(t)), None, "{t}");
        }
    }
    #[test]
    fn subtitles_are_skipped_by_their_left_edge() {
        let f = |v: &[(&str, f32, f32)]| v.iter().map(|(t, x, y)| Line { text: t.to_string(), x: *x, y: *y }).collect::<Vec<_>>();
        let v = f(&[("敵を", 33., 300.), ("撃破したぞ", 260., 302.), ("RAVEN", 400., 240.), ("ノックダウン:", 260., 241.)]);
        assert_eq!(centered(&v), [(260., "ノックタウン:RAVEN".to_string())]);
    }
    #[test]
    fn kill_feed_sides() {
        let own = "summon_92";
        assert_eq!(own_side("summon92R99raven7788", own), Some(Side::Left));
        assert_eq!(own_side("Osurnmon_92raven7788", own), Some(Side::Left));
        assert_eq!(own_side("raven7788-summon_92+18RP", own), Some(Side::Right));
        assert_eq!(own_side("raven7788kestrel41", own), None);
        assert_eq!(own_side("summon_92:gg well played", own), None);
        assert_eq!(own_side("summon_92", own), None);
        assert_eq!(bare_name("[ABCD]summon_92"), own);
    }
    /// (時刻, 通知, 数字) を 0.5 秒ごとに流し、キルになった時刻を返す。
    fn tally(since: f64, v: &[(f64, bool, Option<u32>)]) -> (Vec<f64>, u32) {
        let (mut a, mut out) = (Tally::new(since, false), vec![]);
        for &(t, note, k) in v {
            if note {
                a.note(t);
            }
            if let Some(k) = k {
                a.counter(t, k, &mut out);
            }
            a.settle(t, t, &mut out);
        }
        (out, a.fired)
    }
    #[test]
    fn one_kill_is_counted_once() {
        let k = Some;
        // 通知と同時に数字が増えた
        assert_eq!(tally(0., &[(99., false, k(0)), (100., true, k(1)), (100.5, false, k(1)), (104., false, k(1))]), (vec![100.], 1));
        // 数字が先、通知が後
        assert_eq!(tally(0., &[(100., false, k(1)), (100.5, false, k(1)), (101., true, k(1)), (105., false, k(1))]), (vec![100.], 1));
        // 通知を見落とした
        assert_eq!(tally(0., &[(100., false, k(2)), (100.5, false, k(2)), (101., false, k(2))]), (vec![100.], 2));
        // 1 回だけの誤読
        assert_eq!(tally(0., &[(100., false, k(0)), (100.5, false, k(8)), (101., false, k(0))]), (vec![], 0));
        // 試合の途中から見始めた
        assert_eq!(tally(50., &[(51., false, k(4)), (51.5, false, k(4)), (60., false, k(5)), (60.5, false, k(5))]), (vec![60.], 5));
    }
    #[test]
    fn a_kill_notice_needs_the_counter_when_it_is_readable() {
        let k = Some;
        // 味方のキル: 「撃破」と読めたが、自分のキル数は変わらない
        assert_eq!(tally(0., &[(100., true, k(0)), (101., false, k(0)), (102., false, k(0)), (103., false, k(0))]), (vec![], 0));
        // 数字がまったく読めない画面では通知を信じる。時刻は通知が出たとき
        assert_eq!(tally(0., &[(100., true, None), (102., false, None), (103., false, None)]), (vec![100.], 1));
        // 欄が出ていない = 0 のまま。前の試合で読めていれば、そう判断できる
        let mut a = Tally::new(0., true);
        let mut out = vec![];
        a.note(100.);
        a.settle(103., 103., &mut out);
        assert!(out.is_empty() && a.wait.is_empty());
        // 右上がすべて隠れている (マップなど) 間は待ち、長引けば通知を信じる
        a.note(200.);
        a.settle(203., 199., &mut out);
        assert!(out.is_empty());
        a.settle(206., 199., &mut out);
        assert_eq!(out, [200.]);
        // 数字が遅れて増えた
        assert_eq!(tally(0., &[(100., true, k(0)), (101., false, None), (102.5, false, k(1)), (104., false, k(1))]), (vec![100.], 1));
    }
}
