//! 作り物のゲーム画面を本物の Windows OCR と検出器に通す。
//! 文字の大きさと位置は実際の画面 (16:10 はシーズン 31、16:9 は 2023 年の録画) に合わせた。
//! 書体と背景は代用品なので、実戦の検出率を示すものではない。
use apexclip::counter;
use apexclip::detect::{Detector, Event, Screen};
use std::path::Path;

pub struct Hud {
    w: u32,
    h: u32,
    px: Vec<f32>,
    /// 文字の明るさ
    level: f32,
}
pub struct Frame(Vec<u8>, u32, u32);

pub fn sprite(name: &str) -> (Vec<u8>, usize, usize) {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/hud/{name}.png"));
    let mut r = png::Decoder::new(std::fs::File::open(&p).unwrap()).read_info().unwrap();
    let mut b = vec![0; r.output_buffer_size()];
    let i = r.next_frame(&mut b).unwrap();
    assert_eq!(i.color_type, png::ColorType::Grayscale);
    (b, i.width as usize, i.height as usize)
}

impl Hud {
    /// まだらな背景。明るさは揺らし、縞と塊を入れて文字以外の線も作る。
    pub fn new(w: u32, h: u32, seed: u32) -> Self {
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
        Self { w, h, px, level: 250. }
    }
    pub fn scale(&self) -> f32 {
        (self.w as f32 / 1920.).min(self.h as f32 / 1080.)
    }
    /// 1080p の座標 (吸着先つき) を画面の座標に。
    pub fn at(&self, pin: (f32, f32), x: f32, y: f32) -> (f32, f32) {
        let s = self.scale();
        (x * s + (self.w as f32 - 1920. * s) * pin.0, y * s + (self.h as f32 - 1080. * s) * pin.1)
    }
    pub fn plate(&mut self, pin: (f32, f32), r: [f32; 4], level: f32, alpha: f32) {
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
    pub fn text(&mut self, pin: (f32, f32), name: &str, x: f32, y: f32, align: f32) {
        let (b, w, h) = sprite(name);
        self.stamp(pin, &b, w, h, x - w as f32 * align, y - h as f32 / 2., 1.);
    }
    pub fn stamp(&mut self, pin: (f32, f32), b: &[u8], w: usize, h: usize, x: f32, y: f32, k: f32) {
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
                    *p += (self.level - *p) * m / 255.;
                }
            }
        }
    }
    /// 数字を並べ、右端を返す。right なら x を右端として左へ並べる。
    pub fn digits(&mut self, x: f32, y: f32, height: f32, n: u32, right: bool, level: f32) -> f32 {
        let d: Vec<_> = n.to_string().chars().map(|c| counter::sample(c.to_digit(10).unwrap())).collect();
        let k = height / d[0].2 as f32;
        let w: f32 = d.iter().map(|d| d.1 as f32 * k + 2.).sum::<f32>() - 2.;
        let mut x = if right { x - w } else { x };
        self.level = level;
        for (b, w, h) in &d {
            self.stamp(TR, b, *w, *h, x, y, k);
            x += *w as f32 * k + 2.;
        }
        self.level = 250.;
        x - 2.
    }
    pub fn done(self) -> Frame {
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

pub const MID: (f32, f32) = (0.5, 0.5);
pub const TR: (f32, f32) = (1., 0.);
pub const BL: (f32, f32) = (0., 1.);
pub const TM: (f32, f32) = (0.5, 0.);

/// 画面に出ているもの。
#[derive(Clone, Default)]
pub struct Show {
    /// 中央下の通知 (画像名, 中央からの 1080p での y)
    pub notes: Vec<(&'static str, f32)>,
    /// 字幕 (上の行から)
    pub subs: Vec<&'static str>,
    /// 残り部隊数 (0 = 右上の表示なし)
    pub squads: u32,
    /// キル, アシスト。どちらも 0 なら欄が出ない
    pub count: (u32, u32),
    pub knocks: u32,
    pub name: &'static str,
    pub bleed: bool,
    /// キルログ (左, 右) 新しい順
    pub feed: Vec<(&'static str, &'static str)>,
    /// 勝った直後の表示 (中央の大きな帯 / 下の小さな紋章)
    pub champion: Option<bool>,
    /// 結果画面。(見出しの帯の y, 見出し, 順位)
    pub result: Option<(f32, &'static str, Option<u32>)>,
    /// 降下中の明るい空
    pub sky: bool,
    /// 中央下の、降下に関する表示
    pub drop: Vec<(&'static str, f32)>,
}

pub fn draw(size: (u32, u32), seed: u32, s: &Show) -> Frame {
    let mut h = Hud::new(size.0, size.1, seed);
    if let Some((y, title, rank)) = s.result {
        h.plate(TM, [0., 0., 1920., 100.], 40., 0.95);
        if y < 170. {
            h.text(TM, "tabs", 960., 42., 0.5);
        } else {
            h.plate(TM, [590., 88., 900., 44.], 35., 0.95);
            h.text(TM, "tabs31", 960., 44., 0.5);
            h.text(TM, "subtabs31", 946., 110., 0.5);
        }
        h.plate(TM, [110., y - 38., 1700., 76.], 60., 0.92);
        h.text(TM, title, 960., y, 0.5);
        if let Some(r) = rank {
            h.text(TM, "rank", 1303., y, 0.);
            h.level = 220.;
            let mut x = 1407.;
            for d in r.to_string().chars() {
                let (b, dw, dh) = counter::sample(d.to_digit(10).unwrap());
                h.stamp(TM, &b, dw, dh, x, y - 21., 42. / dh as f32);
                x += dw as f32 * 42. / dh as f32 + 4.;
            }
            let (b, rw, rh) = counter::rank_sample();
            h.stamp(TM, &b, rw, rh, x + 4., y - 32., 2.);
            h.level = 250.;
            h.text(TM, "squadkills", 1569., y, 0.);
        }
        return h.done();
    }
    if let Some(big) = s.champion {
        if big {
            h.plate(MID, [0., 405., 1920., 200.], 70., 0.8);
            h.text(MID, "champion", 960., 510., 0.5);
        } else {
            h.plate((0.5, 1.), [800., 950., 320., 64.], 50., 0.8);
            let (b, cw, ch) = counter::champion_sample();
            h.stamp((0.5, 1.), &b, cw, ch, 960. - cw as f32, 982. - ch as f32, 2.);
        }
        return h.done();
    }
    if s.sky {
        h.px.iter_mut().for_each(|p| *p = 185. + *p * 0.13);
    }
    if s.squads > 0 {
        h.plate(TR, [1610., 50., 130., 33.], if s.sky { 130. } else { 25. }, if s.sky { 0.6 } else { 0.85 });
        h.plate(TR, [1740., 50., 50., 33.], 240., 0.95);
        let (b, tw, th) = counter::squads_sample();
        h.stamp(TR, &b, tw, th, 1647., 57., 1.);
        h.digits(1641., 57., 17., s.squads, true, 250.);
    }
    if s.squads > 0 && (s.count.0 + s.count.1 + s.knocks) > 0 {
        let mut x = 1507.;
        if s.count.0 + s.count.1 > 0 {
            h.plate(TR, [1450., 92., 145., 33.], 25., 0.85);
            x = h.digits(x, 100., 17., s.count.0, false, 250.);
            // 握手のアイコン
            h.plate(TR, [x + 10., 101., 30., 16.], 240., 1.);
            x = h.digits(x + 52., 100., 17., s.count.1, false, 250.);
        } else {
            x = 1578.;
        }
        h.plate(TR, [x + 8., 92., 72., 33.], 245., 1.);
        let (b, iw, ih) = counter::icon_sample();
        let k: Vec<u8> = b.iter().map(|v| 255 - v).collect();
        h.level = 8.;
        h.stamp(TR, &k, iw, ih, x + 18., 94., 1.);
        h.digits(x + 49., 101., 13., s.knocks, false, 20.);
        h.level = 250.;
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
    for (n, y) in &s.drop {
        let w = sprite(n).1 as f32;
        h.plate(MID, [960. - w / 2. - 20., y - 18., w + 40., 36.], 90., 0.6);
        h.text(MID, n, 960., *y, 0.5);
    }
    for (n, y) in &s.notes {
        let w = sprite(n).1 as f32;
        h.plate(MID, [960. - w / 2. - 8., y - 17., w + 16., 34.], 45., 0.55);
        h.text(MID, n, 960., *y, 0.5);
    }
    h.done()
}

/// 日本語 OCR のない PC では飛ばす。CI では REQUIRE_OCR を付けて必ず通す。
pub fn ready() -> bool {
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
pub fn play(size: (u32, u32), scenes: &[(Show, u32)]) -> Vec<(f64, Event)> {
    let mut d = Detector::new().expect("Windows の日本語 OCR が必要");
    if std::env::var_os("TRACE").is_some() {
        d.trace = Some(Box::new(|k, t| println!("      {k:5} {t}")));
    }
    let (mut n, mut out) = (0u32, vec![]);
    for (s, k) in scenes {
        // 背景を 3 通り使い回す
        let mut frames: Vec<Frame> = (0..3.min(*k)).map(|i| draw(size, n + i, s)).collect();
        for i in 0..*k {
            let t = n as f64 / 2.;
            let f = &mut frames[i as usize % 3];
            for (at, e) in d.step(t, f).unwrap() {
                println!("{size:?} {at:5.1} (+{:.1}) {e:?}", t - at);
                out.push((at, e));
            }
            n += 1;
        }
    }
    out
}
pub fn names(v: &[(f64, Event)]) -> Vec<Event> {
    v.iter().map(|e| e.1.clone()).collect()
}
pub const SIZES: [(u32, u32); 4] = [(1920, 1200), (1920, 1080), (2560, 1440), (1680, 1050)];

pub fn playing() -> Show {
    Show { squads: 20, name: "name", ..Default::default() }
}

