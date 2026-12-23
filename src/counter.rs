//! 画面右上の「n 部隊残存」と「キル / アシスト / ノック」を、字形の照合だけで読む。
//!
//! 通知と違って試合が終わるまで出続けるので、1 回読み損ねても次で取り返せる。
//! OCR も言語パックも要らず、明るい空に重なって薄くなっても読める。
//! 字形と位置は 2023 年と 2026 年 (シーズン 31) の画面で同じだった。

const H: usize = 16;
const W: usize = 12;
/// 高さ 16 に揃えた字形の濃さ (0..=9)。実際の画面から平均した。
#[rustfmt::skip]
const GLYPHS: [[&str; H]; 10] = [
// 0  n=9
    ["014788886300","158997899930","388510017970","396100002990","394000001890","394000001890","394000001890","394000001880","395000001880","395000001880","394000001880","395000001890","396000002880","299510026970","059987789930","004899996200"],
// 1  n=12
    ["000699950000","000499990000","000027990000","000004990000","000003990000","000003990000","000003890000","000003890000","000003890000","000003990000","000003990000","000003990000","000003990000","000003990000","000003890000","000001660000"],
// 2  n=7
    ["002699974000","049987899400","079710049920","078100018940","032000006950","000000018920","000000049700","000000289200","000002994000","000017930000","000179500000","001797000000","007984000000","069996111000","089999887500","036888776400"],
// 3  n=3
    ["029999999500","028889999810","000112999500","000000896000","000003982000","000029960000","000089993000","000199999500","000003469930","000000006940","001000004950","065000004960","099100006940","099510049920","059998899700","004999994100"],
// 4  n=4
    ["000000388200","000002999600","000005999600","000039999600","000189899600","000384159600","004960029600","017920029700","039700049700","189700079910","299998999960","299999999980","013202699950","000000069920","000000039700","000000006300"],
// 5  n=3
    ["006898882100","049973330000","049930000000","059710000000","059500000000","049720000000","049997773000","024444698300","000000059920","000000007930","000000002930","000000001930","013100006930","045300048920","016822478500","002899994200"],
// 6  n=2
    ["003699985200","018998899600","059710059900","079300005920","089300000300","079400000000","099952331000","099999999500","099721239930","099300005970","099200003990","099200003990","079300004990","049722249930","008999999700","000457785000"],
// 7  n=2
    ["057999997500","049999999900","003211399900","000000069900","000000079700","000000199200","000000397100","000000895000","000001990000","000005980000","000007930000","000029920000","000079810000","000089400000","000199100000","000184000000"],
// 8  n=2
    ["001599964000","038999999700","159832259930","179300007940","179100006940","169300008940","048843469900","038999999800","059988889810","189611136940","398100003960","497100002970","497100003990","399611139940","159999999920","014799986300"],
// 9  n=2
    ["004999999610","028983589960","069700005980","069200002890","099200001680","099300002970","089810006990","018984459990","004987789990","000220135960","000000002960","014200002960","048600002990","018952228980","015899999830","001378665100"],
];

/// 切り抜きの位置 (1080p 基準で右上に吸着) と、読む前の拡大率。
/// 「部隊残存」の濃さ (0..=9)。1080p での実寸。
const TH: usize = 17;
const TW: usize = 73;
#[rustfmt::skip]
const TEXT: [&str; TH] = [
    "0013631001345554201466551043000353001466666620253145300000000373000000000",
    "3457875534666677402665783045201563001357765421475347610022223685222222221",
    "4776667745753268402751685578645786420025520135787667720157777887777777763",
    "1552015523640066102742764678888776520025520146787655510045568865555555552",
    "0451005413640274002745730236887311200037766532476323410000037621222222210",
    "0462036413641672002746720256666302310047668544687656510000047424555555420",
    "3575467535743860002744743666656535510265237433577534310000366215555678620",
    "5666666656742672003731575445767775300475136322367534431002684001113577410",
    "3444444435740375003730485246777873002576567445678656751036872000003653000",
    "2456565413640057202730387565577861001344676334578546830278873121236753221",
    "3676567523640027402741597532588763000000475100146547610255674577678876764",
    "4641014523740017502756862014787676200000473000015787200001474466568865554",
    "4630003523641048402744410267566347610002651000004882000000463000015620000",
    "3630003523655887202640015762046204740004630000158851163000463000015620000",
    "3776667634653441002740048520046200110036510025776772373000463000015630000",
    "4786677634640000003740022014675100000366200377631367872000463003667620000",
    "2542113312430000001430000015652000000242000243100025730000242003665310000",
];
/// ノックのアイコンの明るさ (0..=9)。白い板に黒い模様。
const IH: usize = 26;
const IW: usize = 28;
#[rustfmt::skip]
const ICON: [&str; IH] = [
    "5788999999998877777777888999",
    "6789999999887665555556678899",
    "7889998888876555555555557888",
    "7899998778876566777776656887",
    "8999987567766678888887766776",
    "9999875445666678899987766655",
    "9999864344333457899986433334",
    "9998743443111246899875311123",
    "9998754431100135788753110012",
    "9998765321011113577631100001",
    "9999886420001112477531010001",
    "9999987531000112578631110013",
    "9999987643110124688753110124",
    "9999987665321246788875311356",
    "9999876567644456677766544576",
    "9999976468877665444455677886",
    "9999986457888864222234689976",
    "9999987546899763100113689875",
    "9999988645788752100013688854",
    "9999998754577642100013688655",
    "9999999865456631000013676556",
    "9999999886545542100014665567",
    "9999999987655653211125666678",
    "9999999998877775322246777889",
    "9999999999888876433346788899",
    "9999999998888876544456889999",
];
/// 「n 部隊残存」の範囲 (x, y, w, h, 拡大率)。1080p・右上基準
pub const SQUADS: (f32, f32, f32, f32, u32) = (1596., 44., 164., 44., 2);

pub const REGION: (f32, f32, f32, f32, u32) = (1440., 86., 440., 40., 2);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Counters {
    /// (キル, アシスト)。どちらも 0 の間は欄が出ない
    pub kills: Option<(u32, u32)>,
    /// ノック。0 でキルもアシストも 0 の間は欄が出ない
    pub knocks: Option<u32>,
}

/// 明るい画素のかたまり 1 つ。
struct Blob {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    px: Vec<(usize, usize)>,
}

fn blobs(g: &[u8], w: usize, h: usize, level: u8) -> Vec<Blob> {
    let mut seen = vec![false; w * h];
    let mut out = vec![];
    let mut stack = vec![];
    for s in 0..w * h {
        if seen[s] || g[s] < level {
            continue;
        }
        seen[s] = true;
        stack.push(s);
        let mut px = vec![];
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            px.push((x, y));
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let n = ny * w + nx;
                    if !seen[n] && g[n] >= level {
                        seen[n] = true;
                        stack.push(n);
                    }
                }
            }
        }
        out.push(Blob { x: x0, y: y0, w: x1 - x0 + 1, h: y1 - y0 + 1, px });
    }
    out
}

/// 縦横比を保って H x W の枠に収める。
fn shrink(b: &Blob) -> [[f32; W]; H] {
    let mut m = vec![false; b.w * b.h];
    for &(x, y) in &b.px {
        m[(y - b.y) * b.w + x - b.x] = true;
    }
    let nw = ((b.w * H) as f32 / b.h as f32).round().clamp(1., W as f32) as usize;
    let off = (W - nw) / 2;
    let (sy, sx) = (b.h as f32 / H as f32, b.w as f32 / nw as f32);
    let mut out = [[0.; W]; H];
    for (r, row) in out.iter_mut().enumerate() {
        for c in 0..nw {
            let (y0, y1, x0, x1) = (r as f32 * sy, (r + 1) as f32 * sy, c as f32 * sx, (c + 1) as f32 * sx);
            let mut s = 0.;
            for y in y0 as usize..(y1.ceil() as usize).min(b.h) {
                for x in x0 as usize..(x1.ceil() as usize).min(b.w) {
                    if m[y * b.w + x] {
                        s += (y1.min(y as f32 + 1.) - y0.max(y as f32)) * (x1.min(x as f32 + 1.) - x0.max(x as f32));
                    }
                }
            }
            row[c + off] = s / (sy * sx);
        }
    }
    out
}

fn correlate(a: &[[f32; W]; H], b: &[[f32; W]; H]) -> f32 {
    let n = (W * H) as f32;
    let mean = |m: &[[f32; W]; H]| m.iter().flatten().sum::<f32>() / n;
    let (ma, mb) = (mean(a), mean(b));
    let (mut ab, mut aa, mut bb) = (0., 0., 0.);
    for (x, y) in a.iter().flatten().zip(b.iter().flatten()) {
        ab += (x - ma) * (y - mb);
        aa += (x - ma) * (x - ma);
        bb += (y - mb) * (y - mb);
    }
    ab / (aa * bb).sqrt().max(1e-6)
}

fn templates() -> &'static [[[f32; W]; H]; 10] {
    static T: std::sync::OnceLock<[[[f32; W]; H]; 10]> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        GLYPHS.map(|g| g.map(|r| std::array::from_fn(|i| (r.as_bytes()[i] - b'0') as f32 / 9.)))
    })
}

/// 数字 1 文字。紛らわしいときは None。
fn digit(b: &Blob) -> Option<u32> {
    let m = shrink(b);
    let mut s: Vec<(f32, u32)> = templates().iter().zip(0..).map(|(t, d)| (correlate(&m, t), d)).collect();
    s.sort_by(|a, b| b.0.total_cmp(&a.0));
    // 実画面での正解は 0.79 以上、2 位との差は 0.08 以上だった
    (s[0].0 > 0.72 && s[0].0 - s[1].0 > 0.05).then_some(s[0].1)
}

struct Number {
    x0: f32,
    x1: f32,
    y: f32,
    h: f32,
    value: u32,
}

/// 左から順に並んだ数。
fn numbers(g: &[u8], w: usize, h: usize, level: u8) -> Vec<Number> {
    let mut d: Vec<(Blob, u32)> = blobs(g, w, h, level)
        .into_iter()
        .filter(|b| (19..=42).contains(&b.h) && b.w <= 30 && b.w * 6 >= b.h)
        .filter_map(|b| digit(&b).map(|d| (b, d)))
        .collect();
    d.sort_by_key(|b| b.0.x);
    let mut out: Vec<Number> = vec![];
    for (b, v) in d {
        let (x0, y, bh) = (b.x as f32, b.y as f32, b.h as f32);
        match out.last_mut() {
            Some(n) if x0 - n.x1 <= 0.5 * n.h && (y - n.y).abs() < 5. && (bh - n.h).abs() < 6. => {
                n.value = n.value * 10 + v;
                n.x1 = x0 + b.w as f32;
            }
            _ => out.push(Number { x0, x1: x0 + b.w as f32, y, h: bh, value: v }),
        }
    }
    out
}

/// REGION を拡大した輝度画像から読む。
pub fn read(g: &[u8], w: u32, h: u32) -> Counters {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || g.len() != w * h {
        return Default::default();
    }
    // キルとアシストは暗い板に白い数字。ふだんは白、暗い演出の間は灰色になる
    let ka = [185, 150].into_iter().find_map(|level| {
        let n = numbers(g, w, h, level);
        let mut hit = n.iter().zip(n.iter().skip(1)).filter(|(a, b)| {
            // 間に握手のアイコンが入る。1080p で約 52px
            GAP.contains(&(b.x0 - a.x1)) && (a.y - b.y).abs() < 6. && (a.h - b.h).abs() < 7. && a.value < 60 && b.value < 60
                && beside(g, w, a) < 130
        });
        let (a, b) = hit.next()?;
        hit.next().is_none().then_some((a.value, b.value, b.x1, b.y))
    });
    // ノックは白い板に黒い数字。アイコンを見つけて、すぐ右を読む
    let (sm, sw, sh) = half(g, w, h);
    let knocks = locate(&sm, sw, sh, icon(), (IW, IH), 40).filter(|b| b.0 > 0.6).and_then(|(_, x, y)| {
        let (x0, y0) = ((x + IW) * 2 - 2, y * 2 + 2);
        let (cw, ch) = (56.min(w - x0.min(w)), 42.min(h - y0));
        if cw < 20 {
            return None;
        }
        // 赤い演出の間も読めるよう、アイコンの明暗に合わせて反転・引き伸ばす
        let mut v: Vec<f32> = (y..y + IH).flat_map(|r| &sm[r * sw + x..r * sw + x + IW]).copied().collect();
        v.sort_unstable_by(f32::total_cmp);
        let (lo, hi) = (v[v.len() / 20], v[v.len() * 7 / 10]);
        let c: Vec<u8> =
            (y0..y0 + ch).flat_map(|r| &g[r * w + x0..r * w + x0 + cw]).map(|p| ((hi - *p as f32) / (hi - lo).max(8.) * 255.).clamp(0., 255.) as u8).collect();
        [128, 100, 165, 75].into_iter().find_map(|level| {
            let n = numbers(&c, cw, ch, level);
            let n = n.first()?;
            (n.x0 <= 16. && n.value < 60).then_some(n.value)
        })
    });
    Counters { kills: ka.map(|k| (k.0, k.1)), knocks }
}
/// 数字と次の数字の間 (アイコンが入る)
const GAP: std::ops::RangeInclusive<f32> = 90. ..=118.;

/// 数字の左右の明るさ (中央値)。空や雪の模様を数字と間違えないよう、板の色を確かめる。
fn beside(g: &[u8], w: usize, n: &Number) -> u8 {
    let (y0, y1) = (n.y as usize, (n.y + n.h) as usize);
    let side = |x: f32| -> Vec<u8> {
        let x = (x.max(0.) as usize).min(w - 1);
        (y0..y1).map(|y| g[y * w + x]).collect()
    };
    let mut v = side(n.x0 - 5.);
    v.extend(side(n.x1 + 5.));
    v.sort_unstable();
    v[v.len() / 2]
}

fn centre(rows: &[&str]) -> Vec<f32> {
    let v: Vec<f32> = rows.iter().flat_map(|r| r.bytes().map(|b| (b - b'0') as f32)).collect();
    let m = v.iter().sum::<f32>() / v.len() as f32;
    v.iter().map(|x| x - m).collect()
}
fn text() -> &'static [f32] {
    static T: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
    T.get_or_init(|| centre(&TEXT))
}
fn icon() -> &'static [f32] {
    static T: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
    T.get_or_init(|| centre(&ICON))
}

/// 2 倍の画像を 1080p の実寸に戻す。
fn half(g: &[u8], w: usize, h: usize) -> (Vec<f32>, usize, usize) {
    let (sw, sh) = (w / 2, h / 2);
    let p = |x: usize, y: usize| g[y * w + x] as f32;
    let v = (0..sw * sh)
        .map(|i| {
            let (x, y) = (i % sw * 2, i / sw * 2);
            (p(x, y) + p(x + 1, y) + p(x, y + 1) + p(x + 1, y + 1)) / 4.
        })
        .collect();
    (v, sw, sh)
}

/// 見本 t (平均 0) といちばん似た位置。(似ている度合い -1..=1, x, y)。明るさと濃さの違いは無視する。
fn locate(s: &[f32], sw: usize, sh: usize, t: &[f32], (tw, th): (usize, usize), from: usize) -> Option<(f32, usize, usize)> {
    if sw < tw || sh < th {
        return None;
    }
    let tt: f32 = t.iter().map(|v| v * v).sum();
    let n = (tw * th) as f32;
    let mut best: Option<(f32, usize, usize)> = None;
    for y in 0..=sh - th {
        for x in from.min(sw - tw)..=sw - tw {
            let (mut sum, mut sq, mut dot) = (0f32, 0f32, 0f32);
            for r in 0..th {
                for (p, q) in s[(y + r) * sw + x..][..tw].iter().zip(&t[r * tw..]) {
                    sum += p;
                    sq += p * p;
                    dot += p * q;
                }
            }
            let var = sq - sum * sum / n;
            if var < 36. * n {
                continue; // ほぼ一色
            }
            let c = dot / (var * tt).sqrt();
            if best.map_or(true, |b| c > b.0) {
                best = Some((c, x, y));
            }
        }
    }
    best
}

/// SQUADS を拡大した輝度画像に「部隊残存」があれば Some。数も読めれば Some(Some(n))。
pub fn squads(g: &[u8], w: u32, h: u32) -> Option<Option<u32>> {
    let (w, h) = (w as usize, h as usize);
    if g.len() != w * h || w < TW * 2 || h < TH * 2 {
        return None;
    }
    let (sm, sw, sh) = half(g, w, h);
    // 実画面では、あれば 0.66 以上、なければ 0.24 以下だった
    let (_, x, y) = locate(&sm, sw, sh, text(), (TW, TH), 24).filter(|b| b.0 > 0.45)?;
    let (x, y) = (x * 2, y * 2);
    Some(count(g, w, h, x, y))
}

/// 「部隊残存」(左上が x, y) のすぐ左の数。
fn count(g: &[u8], w: usize, h: usize, x: usize, y: usize) -> Option<u32> {
    // 板の色と文字の色は、確かめた文字そのものから決める
    let mut v: Vec<u8> = (y..y + TH * 2).flat_map(|r| &g[r * w + x..r * w + x + TW * 2]).copied().collect();
    v.sort_unstable();
    let (lo, hi) = (v[v.len() / 5] as f32, v[v.len() * 97 / 100] as f32);
    let (x0, y0, y1) = (x.saturating_sub(84), y.saturating_sub(8), (y + TH * 2 + 8).min(h));
    let cw = x - x0;
    let c: Vec<u8> = (y0..y1).flat_map(|r| &g[r * w + x0..r * w + x]).map(|p| ((*p as f32 - lo) / (hi - lo).max(8.) * 255.).clamp(0., 255.) as u8).collect();
    [128, 165, 100, 195].into_iter().find_map(|level| {
        let n = numbers(&c, cw, y1 - y0, level);
        // 右端の数だけが部隊数
        let n = n.last()?;
        ((8. ..=34.).contains(&(cw as f32 - n.x1)) && (1..=30).contains(&n.value)).then_some(n.value)
    })
}

/// 試験用: 数字 1 文字の画像 (濃さ, 幅, 高さ)。
#[doc(hidden)]
pub fn sample(d: u32) -> (Vec<u8>, usize, usize) {
    let t = &templates()[d as usize];
    let used: Vec<usize> = (0..W).filter(|c| t.iter().any(|r| r[*c] > 0.)).collect();
    let (a, b) = (used[0], used[used.len() - 1] + 1);
    (t.iter().flat_map(|r| r[a..b].iter().map(|v| (v * 255.) as u8)).collect(), b - a, H)
}

/// 試験用: 「部隊残存」の画像 (濃さ, 幅, 高さ)。
#[doc(hidden)]
pub fn squads_sample() -> (Vec<u8>, usize, usize) {
    (TEXT.iter().flat_map(|r| r.bytes().map(|b| (b - b'0') * 28)).collect(), TW, TH)
}

/// 試験用: ノックのアイコン (明るさ, 幅, 高さ)。
#[doc(hidden)]
pub fn icon_sample() -> (Vec<u8>, usize, usize) {
    (ICON.iter().flat_map(|r| r.bytes().map(|b| (b - b'0') * 28)).collect(), IW, IH)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn canvas(back: u8, plate: bool, nums: &[(f32, u32)], glyph_h: f32) -> Option<(u32, u32)> {
        let (w, h) = (880usize, 80usize);
        let mut g = vec![back; w * h];
        if plate {
            for y in 10..74 {
                g[y * w + 60..y * w + 700].fill(25);
            }
        }
        for &(x, v) in nums {
            let mut x = x;
            for d in v.to_string().chars() {
                let (b, sw, sh) = sample(d.to_digit(10).unwrap());
                let k = glyph_h / sh as f32;
                for y in 0..glyph_h as usize {
                    for i in 0..(sw as f32 * k) as usize {
                        // なめらかに拡大する
                        let (v, u) = ((y as f32 + 0.5) / k - 0.5, (i as f32 + 0.5) / k - 0.5);
                        let at = |a: f32, c: f32| {
                            let (a, c) = (a.clamp(0., sh as f32 - 1.) as usize, c.clamp(0., sw as f32 - 1.) as usize);
                            b[a * sw + c] as f32
                        };
                        let (fv, fu) = (v - v.floor(), u - u.floor());
                        let (v, u) = (v.floor(), u.floor());
                        let m = (at(v, u) * (1. - fu) + at(v, u + 1.) * fu) * (1. - fv) + (at(v + 1., u) * (1. - fu) + at(v + 1., u + 1.) * fu) * fv;
                        let p = &mut g[(y + 22) * w + x as usize + i];
                        *p = (*p as f32 + (250. - *p as f32) * m / 255.) as u8;
                    }
                }
                x += sw as f32 * k + 4.;
            }
        }
        read(&g, w as u32, h as u32).kills
    }
    #[test]
    fn reads_kills_and_assists() {
        for d in 0..10 {
            for gh in [24., 34.] {
                let w = sample(d).1 as f32 * gh / H as f32;
                let r = canvas(120, true, &[(165., d), (165. + w + 104., 1)], gh);
                assert_eq!(r, Some((d, 1)), "{d} {gh}");
            }
        }
        let w = (sample(1).1 + sample(2).1) as f32 * 34. / 16. + 4.;
        assert_eq!(canvas(120, true, &[(165., 12), (165. + w + 104., 0)], 34.), Some((12, 0)));
    }
    #[test]
    fn ignores_other_numbers() {
        assert_eq!(canvas(120, true, &[], 34.), None);
        assert_eq!(canvas(120, true, &[(600., 313)], 25.), None); // ダメージだけ
        assert_eq!(canvas(120, true, &[(165., 2), (400., 1)], 34.), None); // 間隔が違う
        assert_eq!(canvas(180, false, &[(165., 2), (290., 1)], 34.), None); // 明るい背景
    }
}
