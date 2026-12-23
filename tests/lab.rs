//! 一時的: 前処理を変えて Windows OCR の読みを比べる。
#[path = "hud/mod.rs"]
#[allow(dead_code, unused_imports)]
mod hud;
use apexclip::detect::Screen;
use apexclip::ocr::Ocr;
use hud::*;

fn blur(g: &[u8], w: usize, h: usize, r: usize) -> Vec<f32> {
    let pass = |src: &[f32], n: usize, m: usize, at: &dyn Fn(usize, usize) -> usize| {
        let mut out = vec![0.; src.len()];
        for j in 0..m {
            let mut acc = vec![0f32; n + 1];
            for i in 0..n {
                acc[i + 1] = acc[i] + src[at(i, j)];
            }
            for i in 0..n {
                let (a, b) = (i.saturating_sub(r), (i + r + 1).min(n));
                out[at(i, j)] = (acc[b] - acc[a]) / (b - a) as f32;
            }
        }
        out
    };
    let f: Vec<f32> = g.iter().map(|x| *x as f32).collect();
    let a = pass(&f, w, h, &|i, j| j * w + i);
    pass(&a, h, w, &|i, j| i * w + j)
}
fn prep(kind: &str, g: &[u8], w: usize, h: usize) -> Vec<u8> {
    match kind {
        "raw" => g.to_vec(),
        "inv" => g.iter().map(|p| 255 - p).collect(),
        "level" => g.iter().map(|p| 255 - ((p.saturating_sub(150)) as u32 * 255 / 105).min(255) as u8).collect(),
        _ => {
            let b = blur(g, w, h, 14);
            g.iter().zip(&b).map(|(p, b)| 255 - ((*p as f32 - b.max(110.) - 12.) * 3.).clamp(0., 255.) as u8).collect()
        }
    }
}
fn scale(g: &[u8], w: usize, h: usize, k: f32) -> (Vec<u8>, usize, usize) {
    let (dw, dh) = ((w as f32 * k) as usize, (h as f32 * k) as usize);
    let mut o = Vec::with_capacity(dw * dh);
    for y in 0..dh {
        for x in 0..dw {
            let (u, v) = (((x as f32 + 0.5) / k - 0.5).max(0.), ((y as f32 + 0.5) / k - 0.5).max(0.));
            let (a, b) = (u as usize, v as usize);
            let (a1, b1) = ((a + 1).min(w - 1), (b + 1).min(h - 1));
            let (fu, fv) = (u - a as f32, v - b as f32);
            let p = |a: usize, b: usize| g[b * w + a] as f32;
            o.push(((p(a, b) * (1. - fu) + p(a1, b) * fu) * (1. - fv) + (p(a, b1) * (1. - fu) + p(a1, b1) * fu) * fv) as u8);
        }
    }
    (o, dw, dh)
}

#[test]
fn compare() {
    let ja = Ocr::new("ja").unwrap();
    let en = Ocr::new("en-US").unwrap();
    let on = |n: Vec<(&'static str, f32)>, subs| Show { notes: n, subs, count: (1, 0), ..playing() };
    let full = vec![("note", 440, 660, 1040, 540)];
    let small = vec![("self", 60, 1025, 370, 62), ("name", 160, 1075, 280, 44), ("feed", 1200, 190, 630, 260)];
    let down = Show { bleed: true, feed: vec![("own", "foe"), ("foe2", "own")], ..playing() };
    let res = |y, t| Show { result: Some((y, t, Some(4))), ..Default::default() };
    let head = vec![("head", 0, 0, 1920, 238)];
    let scenes = vec![
        ("knock", on(vec![("knock", 780.), ("damage", 808.)], vec![]), full.clone()),
        ("knock+sub", on(vec![("knock", 780.)], vec!["sub1", "sub2"]), full.clone()),
        ("kill+sub", on(vec![("kill", 780.)], vec!["sub2"]), full.clone()),
        ("assist+sub", on(vec![("assist", 780.)], vec!["sub3", "sub4"]), full.clone()),
        ("knock_old", on(vec![("knock_old", 780.)], vec![]), full),
        ("down", down, small),
        ("wiped157", res(157., "wiped"), head.clone()),
        ("won192", res(192., "won"), head),
        ("champion", Show { champion: Some(true), ..Default::default() }, vec![("mid", 380, 440, 1160, 260)]),
    ];
    for (name, s, regions) in &scenes {
        for seed in [0, 3] {
            let mut f = draw((1920, 1200), seed, s);
            for &(tag, x, y, w, h) in regions {
                let g = f.gray(x, y, w, h).unwrap();
                for k in [1., 1.5, 2., 3.] {
                    if w as f32 * k > 2000. {
                        continue;
                    }
                    for p in ["raw", "inv", "level", "hat"] {
                        let (a, aw, ah) = scale(&g, w as usize, h as usize, k);
                        let a = prep(p, &a, aw, ah);
                        for (lang, o) in [("ja", &ja), ("en", &en)] {
                            if lang == "en" && !["name", "feed"].contains(&tag) {
                                continue;
                            }
                            let t = std::time::Instant::now();
                            let l = o.read_gray(&a, aw as u32, ah as u32);
                            let ms = t.elapsed().as_millis();
                            let l = l.map(|l| l.iter().map(|l| l.text.clone()).collect::<Vec<_>>().join(" | ")).unwrap_or_else(|e| format!("ERR {e}"));
                            println!("LAB|{tag}|{name}|{seed}|{k}|{p}|{lang}|{ms}ms|{l}");
                        }
                    }
                }
            }
        }
    }
}
