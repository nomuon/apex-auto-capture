//! 作り物のゲーム画面を本物の Windows OCR と検出器に通す。
//! 文字の大きさと位置は実際の画面 (16:10 はシーズン 31、16:9 は 2023 年の録画) に合わせた。
//! 書体と背景は代用品なので、実戦の検出率を示すものではない。
use apexclip::counter;
use apexclip::detect::{Detector, Event, Screen};
use std::path::Path;

struct Hud {
    w: u32,
    h: u32,
    px: Vec<f32>,
}
struct Frame(Vec<u8>, u32, u32);

fn sprite(name: &str) -> (Vec<u8>, usize, usize) {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/hud/{name}.png"));
    let mut r = png::Decoder::new(std::fs::File::open(&p).unwrap()).read_info().unwrap();
    let mut b = vec![0; r.output_buffer_size()];
    let i = r.next_frame(&mut b).unwrap();
    assert_eq!(i.color_type, png::ColorType::Grayscale);
    (b, i.width as usize, i.height as usize)
}

impl Hud {
    /// まだらな背景。明るさは揺らし、縞と塊を入れて文字以外の線も作る。
    fn new(w: u32, h: u32, seed: u32) -> Self {
        let mut px = Vec::with_capacity((w * h) as usize);
        let s = seed as f32;
        for y in 0..h {
            for x in 0..w {
                let (u, v) = (x as f32 / 97. + s, y as f32 / 71. - s);
                let soft = (u.sin() + (v * 1.3).cos() + (u * 0.7 + v).sin()) / 3.;
                let edge = if ((x + y * 2 + seed * 37) / 90) % 5 == 0 { 28. } else { 0. };
                let grain = ((x.wrapping_mul(73856093) ^ y.wrapping_mul(19349663) ^ seed) % 23) as f32;
                px.push((105. + soft * 55. + edge + grain).clamp(0., 235.));
            }
        }
        Self { w, h, px }
    }
    fn scale(&self) -> f32 {
        (self.w as f32 / 1920.).min(self.h as f32 / 1080.)
    }
    /// 1080p の座標 (吸着先つき) を画面の座標に。
    fn at(&self, pin: (f32, f32), x: f32, y: f32) -> (f32, f32) {
        let s = self.scale();
        (x * s + (self.w as f32 - 1920. * s) * pin.0, y * s + (self.h as f32 - 1080. * s) * pin.1)
    }
    fn plate(&mut self, pin: (f32, f32), r: [f32; 4], level: f32, alpha: f32) {
        let s = self.scale();
        let (x, y) = self.at(pin, r[0], r[1]);
        for yy in y as u32..((y + r[3] * s) as u32).min(self.h) {
            for xx in x as u32..((x + r[2] * s) as u32).min(self.w) {
                let p = &mut self.px[(yy * self.w + xx) as usize];
                *p += (level - *p) * alpha;
            }
        }
    }
    /// 高さの中心が y になるように描く。align: 0 = x が左端、0.5 = 中央、1 = 右端
    fn text(&mut self, pin: (f32, f32), name: &str, x: f32, y: f32, align: f32) {
        let (b, w, h) = sprite(name);
        self.stamp(pin, &b, w, h, x - w as f32 * align, y - h as f32 / 2., 1.);
    }
    fn stamp(&mut self, pin: (f32, f32), b: &[u8], w: usize, h: usize, x: f32, y: f32, k: f32) {
        let s = self.scale();
        let (x, y) = self.at(pin, x, y);
        let (dw, dh) = ((w as f32 * k * s) as u32, (h as f32 * k * s) as u32);
        for j in 0..dh {
            for i in 0..dw {
                let (u, v) = ((i as f32 + 0.5) / (k * s) - 0.5, (j as f32 + 0.5) / (k * s) - 0.5);
                let g = |a: i32, c: i32| if a < 0 || c < 0 || a >= w as i32 || c >= h as i32 { 0. } else { b[c as usize * w + a as usize] as f32 };
                let (a, c) = (u.floor(), v.floor());
                let (fu, fv) = (u - a, v - c);
                let (a, c) = (a as i32, c as i32);
                let m = (g(a, c) * (1. - fu) + g(a + 1, c) * fu) * (1. - fv) + (g(a, c + 1) * (1. - fu) + g(a + 1, c + 1) * fu) * fv;
                let (xx, yy) = (x as u32 + i, y as u32 + j);
                if xx < self.w && yy < self.h {
                    let p = &mut self.px[(yy * self.w + xx) as usize];
                    *p += (250. - *p) * m / 255.;
                }
            }
        }
    }
    fn done(self) -> Frame {
        Frame(self.px.iter().map(|p| *p as u8).collect(), self.w, self.h)
    }
}
impl Screen for Frame {
    fn size(&self) -> (u32, u32) {
        (self.1, self.2)
    }
    fn gray(&mut self, x: u32, y: u32, w: u32, h: u32) -> anyhow::Result<Vec<u8>> {
        assert!(x + w <= self.1 && y + h <= self.2);
        Ok((y..y + h).flat_map(|r| self.0[(r * self.1 + x) as usize..][..w as usize].iter().copied()).collect())
    }
}

const MID: (f32, f32) = (0.5, 0.5);
const TR: (f32, f32) = (1., 0.);
const BL: (f32, f32) = (0., 1.);
const TM: (f32, f32) = (0.5, 0.);

/// 画面に出ているもの。
#[derive(Clone, Default)]
struct Show {
    /// 中央下の通知 (画像名, 中央からの 1080p での y)
    notes: Vec<(&'static str, f32)>,
    /// 字幕 (上の行から)
    subs: Vec<&'static str>,
    squads: &'static str,
    /// キル, アシスト
    count: Option<(u32, u32)>,
    name: &'static str,
    bleed: bool,
    /// キルログ (左, 右) 新しい順
    feed: Vec<(&'static str, &'static str)>,
    champion: bool,
    wiped: bool,
}

fn draw(size: (u32, u32), seed: u32, s: &Show) -> Frame {
    let mut h = Hud::new(size.0, size.1, seed);
    if s.wiped {
        h.plate(TM, [0., 0., 1920., 100.], 40., 0.95);
        h.text(TM, "tabs", 960., 42., 0.5);
        h.plate(TM, [110., 130., 1700., 80.], 60., 0.9);
        h.text(TM, "wiped", 960., 157., 0.5);
        h.text(TM, "rank", 1560., 157., 0.5);
        return h.done();
    }
    if s.champion {
        h.plate(MID, [0., 405., 1920., 200.], 70., 0.8);
        h.text(MID, "champion", 960., 510., 0.5);
        return h.done();
    }
    if !s.squads.is_empty() {
        h.plate(TR, [1600., 50., 230., 33.], 25., 0.85);
        h.text(TR, s.squads, 1625., 66., 0.);
    }
    if let Some((k, a)) = s.count {
        h.plate(TR, [1470., 92., 330., 33.], 25., 0.85);
        let mut x = 1522.;
        for v in [k, a] {
            for d in v.to_string().chars() {
                let (b, w, hh) = counter::sample(d.to_digit(10).unwrap());
                h.stamp(TR, &b, w, hh, x, 97., 17. / hh as f32);
                x += 13.;
            }
            x += 51.;
        }
    }
    if !s.name.is_empty() {
        h.plate(BL, [70., 950., 360., 80.], 35., 0.7);
        h.text(BL, s.name, 172., 978., 0.);
    }
    if s.bleed {
        h.plate(BL, [100., 925., 300., 34.], 60., 0.8);
        h.text(BL, "bleed", 158., 942., 0.);
    }
    for (i, (l, r)) in s.feed.iter().enumerate() {
        let y = 222. + 32. * i as f32;
        h.plate(TR, [1430., y - 15., 372., 30.], 40., 0.6);
        h.text(TR, r, 1794., y, 1.);
        // 武器の絵の代わり
        h.plate(TR, [1590., y - 4., 44., 9.], 240., 1.);
        h.plate(TR, [1600., y + 4., 8., 7.], 240., 1.);
        h.text(TR, l, 1570., y, 1.);
    }
    if !s.subs.is_empty() {
        // 通知のすぐ下から、行数ぶん上に伸びる
        let top = 910. - 37. * s.subs.len() as f32;
        h.plate(MID, [456., top - 20., 1004., 37. * s.subs.len() as f32 + 4.], 20., 0.8);
        for (i, t) in s.subs.iter().enumerate() {
            h.text(MID, t, 473., top + 37. * i as f32, 0.);
        }
    }
    for (n, y) in &s.notes {
        let w = sprite(n).1 as f32;
        h.plate(MID, [960. - w / 2. - 8., y - 17., w + 16., 34.], 45., 0.55);
        h.text(MID, n, 960., *y, 0.5);
    }
    h.done()
}

/// 日本語 OCR のない PC では飛ばす。CI では REQUIRE_OCR を付けて必ず通す。
fn ready() -> bool {
    match Detector::new() {
        Ok(_) => true,
        Err(e) if std::env::var_os("REQUIRE_OCR").is_none() => {
            println!("skipped: {e}");
            false
        }
        Err(e) => panic!("{e}"),
    }
}

/// 2fps で (画面, コマ数) を流し、出たイベントを (秒, イベント) で返す。
fn play(size: (u32, u32), scenes: &[(Show, u32)]) -> Vec<(f64, Event)> {
    let mut d = Detector::new().expect("Windows の日本語 OCR が必要");
    if std::env::var_os("TRACE").is_some() {
        d.trace = Some(Box::new(|k, t| println!("      {k:5} {t}")));
    }
    let (mut n, mut out) = (0u32, vec![]);
    for (s, k) in scenes {
        for _ in 0..*k {
            let t = n as f64 / 2.;
            let mut f = draw(size, n % 7, s);
            for (at, e) in d.step(t, &mut f).unwrap() {
                println!("{size:?} {at:5.1} (+{:.1}) {e:?}", t - at);
                out.push((at, e));
            }
            n += 1;
        }
    }
    out
}
fn names(v: &[(f64, Event)]) -> Vec<Event> {
    v.iter().map(|e| e.1.clone()).collect()
}
const SIZES: [(u32, u32); 4] = [(1920, 1200), (1920, 1080), (2560, 1440), (1680, 1050)];

fn playing() -> Show {
    Show { squads: "squads20", name: "name", ..Default::default() }
}

#[allow(dead_code)]
fn notices_are_found_with_and_without_subtitles() {
    if !ready() {
        return;
    }
    // 字幕あり (780)・字幕なしで下がった位置・通知が 2 つ重なった位置
    for size in SIZES {
        // 2023 年の文面
        let old = Show { notes: vec![("knock_old", 780.)], ..playing() };
        assert_eq!(names(&play(size, &[(playing(), 6), (old, 5)])), [Event::MatchStart, Event::Knock], "{size:?} old");
        for (y, subs) in [(780., vec!["sub1", "sub2"]), (780., vec![]), (850., vec![]), (900., vec![]), (742., vec!["sub1", "sub2", "sub1"])] {
            let on = Show { notes: vec![("knock", y), ("damage", y + 28.)], subs: subs.clone(), ..playing() };
            let v = play(size, &[(playing(), 6), (on, 5), (playing(), 6)]);
            assert_eq!(names(&v), [Event::MatchStart, Event::Knock], "{size:?} y={y} subs={}", subs.len());
        }
        let two = Show { notes: vec![("knock2", 746.), ("kill", 780.)], subs: vec!["sub1", "sub2"], ..playing() };
        let v = play(size, &[(playing(), 6), (two, 5), (playing(), 8)]);
        assert_eq!(names(&v), [Event::MatchStart, Event::Knock, Event::Kill], "{size:?} stacked");
    }
}

#[allow(dead_code)]
fn assists_and_subtitles_are_not_kills() {
    if !ready() {
        return;
    }
    for size in SIZES {
        for n in ["assist", "assist_old"] {
            let on = Show { notes: vec![(n, 780.)], subs: vec!["sub1", "sub2"], count: Some((0, 1)), ..playing() };
            assert_eq!(names(&play(size, &[(playing(), 6), (on, 6)])), [Event::MatchStart], "{size:?} {n}");
        }
        // 味方のキルの台詞。折り返した 2 行目には「名前:」がない
        for subs in [vec!["sub5"], vec!["sub3", "sub4"], vec!["sub1", "sub3", "sub4", "sub5"]] {
            for count in [None, Some((0, 1)), Some((2, 0))] {
                let base = Show { count, ..playing() };
                let on = Show { subs: subs.clone(), ..base.clone() };
                let v = play(size, &[(base, 6), (on, 12)]);
                assert_eq!(names(&v), [Event::MatchStart], "{size:?} {subs:?} {count:?}");
            }
        }
    }
}

#[allow(dead_code)]
fn a_kill_notice_without_a_new_kill_is_dropped() {
    if !ready() {
        return;
    }
    // 通知と読める文が出ても、右上の自分のキル数が増えなければキルにしない
    for size in SIZES {
        let base = Show { count: Some((2, 1)), ..playing() };
        let on = Show { notes: vec![("kill", 780.)], ..base.clone() };
        assert_eq!(names(&play(size, &[(base.clone(), 6), (on, 6), (base, 10)])), [Event::MatchStart], "{size:?}");
    }
}

#[allow(dead_code)]
fn a_missed_notice_is_recovered() {
    if !ready() {
        return;
    }
    for size in SIZES {
        // 右上のキル数だけが増えた
        let after = Show { count: Some((1, 0)), ..playing() };
        let v = play(size, &[(playing(), 14), (after, 10)]);
        assert_eq!(names(&v), [Event::MatchStart, Event::Kill], "{size:?} counter");
        // 通知と数字の両方が見えても 1 回
        let note = Show { notes: vec![("kill", 780.)], ..playing() };
        let both = Show { notes: vec![("kill", 780.)], count: Some((1, 0)), ..playing() };
        let after = Show { count: Some((1, 0)), ..playing() };
        let v = play(size, &[(playing(), 14), (note, 1), (both, 3), (after, 10)]);
        assert_eq!(names(&v), [Event::MatchStart, Event::Kill], "{size:?} both");
        // キルログだけに自分のノックが出た
        let feed = Show { feed: vec![("own", "foe"), ("foe2", "foe3")], ..playing() };
        let v = play(size, &[(playing(), 30), (feed, 12)]);
        assert_eq!(names(&v), [Event::MatchStart, Event::Knock], "{size:?} feed");
    }
}

#[allow(dead_code)]
fn a_whole_match_with_a_loss() {
    if !ready() {
        return;
    }
    for size in SIZES {
        let down = Show { bleed: true, count: Some((1, 0)), feed: vec![("foe2", "own")], ..playing() };
        let v = play(
            size,
            &[
                (Show::default(), 6),
                (playing(), 30),
                (Show { notes: vec![("knock", 780.)], subs: vec!["sub2"], ..playing() }, 4),
                (playing(), 6),
                (Show { notes: vec![("kill", 780.)], count: Some((1, 0)), ..playing() }, 4),
                (Show { count: Some((1, 0)), ..playing() }, 20),
                (down, 8),
                (Show { squads: "", ..Default::default() }, 4),
                (Show { wiped: true, ..Default::default() }, 20),
            ],
        );
        let e = names(&v);
        assert_eq!(e[..5], [Event::MatchStart, Event::Knock, Event::Kill, Event::Knocked, Event::Killed], "{size:?}");
        assert_eq!(e[5..], [Event::MatchEnd { placement: Some(20), kills: 1 }], "{size:?}");
    }
}

#[allow(dead_code)]
fn a_win() {
    if !ready() {
        return;
    }
    for size in SIZES {
        let v = play(size, &[(playing(), 6), (Show { squads: "squads3", ..playing() }, 10), (Show { champion: true, ..Default::default() }, 8)]);
        assert_eq!(names(&v), [Event::MatchStart, Event::Champion], "{size:?}");
    }
}

#[allow(dead_code)]
fn being_moved_to_a_teammate_means_death() {
    if !ready() {
        return;
    }
    for size in SIZES {
        // 観戦に移ると、味方のキル数と名前になる
        let mate = Show { name: "mate", count: Some((4, 2)), ..playing() };
        let v = play(size, &[(playing(), 60), (mate, 14)]);
        assert_eq!(names(&v), [Event::MatchStart, Event::Killed], "{size:?}");
    }
}

/// 1 回の判定にかかる時間。0.5 秒ごとに呼ぶので、これを十分に下回る必要がある。
#[allow(dead_code)]
fn timing() {
    if !ready() {
        return;
    }
    let busy = Show {
        notes: vec![("knock", 780.), ("damage", 808.)],
        subs: vec!["sub1", "sub2"],
        count: Some((3, 1)),
        feed: vec![("own", "foe"), ("foe2", "foe3")],
        ..playing()
    };
    for size in SIZES {
        let mut d = Detector::new().unwrap();
        let mut f = draw(size, 1, &busy);
        for i in 0..6 {
            d.step(i as f64 / 2., &mut f).unwrap();
        }
        let t = std::time::Instant::now();
        for i in 6..46 {
            d.step(i as f64 / 2., &mut f).unwrap();
        }
        let ms = t.elapsed().as_secs_f64() * 1e3 / 40.;
        println!("TIMING {size:?} {ms:.1} ms/step");
        assert!(ms < 250., "{ms}");
    }
}

fn cases() -> Vec<(&'static str, Vec<(Show, u32)>, &'static str)> {
    let p = playing;
    let n = |n: Vec<(&'static str, f32)>, subs: Vec<&'static str>| vec![(p(), 6), (Show { notes: n, subs, ..p() }, 5), (p(), 10)];
    let c = |k| Some((k, 0));
    vec![
        ("S31 knock, subtitles", n(vec![("knock", 780.), ("damage", 808.)], vec!["sub1", "sub2"]), "Knock"),
        ("S31 knock, no subtitles", n(vec![("knock", 780.), ("damage", 808.)], vec![]), "Knock"),
        ("S31 knock, lower", n(vec![("knock", 900.), ("damage", 928.)], vec![]), "Knock"),
        ("S31 two knocks stacked", n(vec![("knock2", 746.), ("knock", 780.)], vec!["sub2"]), "Knock"),
        ("2023 knock", n(vec![("knock_old", 780.)], vec!["sub2"]), "Knock"),
        ("kill, counter up", vec![(p(), 14), (Show { notes: vec![("kill", 780.)], count: c(1), ..p() }, 5), (Show { count: c(1), ..p() }, 10)], "Kill"),
        ("kill, notice missed", vec![(p(), 14), (Show { count: c(1), ..p() }, 14)], "Kill"),
        ("assist", vec![(p(), 14), (Show { notes: vec![("assist", 780.)], count: Some((0, 1)), ..p() }, 5), (Show { count: Some((0, 1)), ..p() }, 10)], "-"),
        ("mate kill, subtitle", n(vec![], vec!["sub5"]), "-"),
        ("mate kill, wrapped subtitle", n(vec![], vec!["sub3", "sub4"]), "-"),
    ]
}
#[test]
fn table() {
    if !ready() {
        return;
    }
    for size in SIZES {
        for (name, scenes, want) in cases() {
            let got: Vec<String> = names(&play(size, &scenes)).iter().map(|e| format!("{e:?}")).filter(|e| e != "MatchStart").collect();
            let got = if got.is_empty() { "-".to_string() } else { got.join("+") };
            println!("TABLE|new|{}x{}|{name}|want {want}|got {got}|{}", size.0, size.1, if got == want { "ok" } else { "NG" });
        }
    }
}
