//! 開発用: 録画を検出器に流してイベントを出力する。
//! ffmpeg -i x.mp4 -vf fps=2 -f rawvideo -pix_fmt gray - | replay 1920 1080 [-v]
use apexclip::detect::{Detector, Screen};
use std::io::Read;
struct Frame(Vec<u8>, u32, u32);
impl Screen for Frame {
    fn size(&self) -> (u32, u32) {
        (self.1, self.2)
    }
    fn gray(&mut self, x: u32, y: u32, w: u32, h: u32) -> anyhow::Result<Vec<u8>> {
        let mut v = Vec::with_capacity((w * h) as usize);
        for r in y..y + h {
            v.extend_from_slice(&self.0[(r * self.1 + x) as usize..][..w as usize]);
        }
        Ok(v)
    }
}
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let (w, h) = (a[1].parse()?, a[2].parse()?);
    let mut d = Detector::new()?;
    if a.iter().any(|x| x == "-v") {
        d.trace = Some(Box::new(|k, t| println!("      {k:5} {t}")));
    }
    let mut f = Frame(vec![0; (w * h) as usize], w, h);
    let mut inp = std::io::stdin().lock();
    let (mut n, mut cost) = (0u32, 0f64);
    while inp.read_exact(&mut f.0).is_ok() {
        let t = n as f64 / 2.;
        if d.trace.is_some() {
            println!("--- {t:.1}");
        }
        let s = std::time::Instant::now();
        for (t, e) in d.step(t, &mut f)? {
            println!("{:3}:{:04.1} {e:?}", (t / 60.) as u32, t % 60.);
        }
        cost += s.elapsed().as_secs_f64();
        n += 1;
    }
    println!("END {n} frames, {:.1} ms/step", cost * 1e3 / n.max(1) as f64);
    Ok(())
}
