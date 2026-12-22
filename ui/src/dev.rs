//! 開発用: 画面を PNG に書き出して終わる。
//! apexclip-ui --shot <clips|settings|mini> out.png [--size WxH] [--scale 1.5] [--do "手順; 手順"]
//! 手順: move x y / click x y / down x y / up x y / key [Ctrl+]Name / text 文字 / scroll dy / wait ms
use eframe::egui::{self, pos2, vec2, Event, Key, Modifiers, PointerButton, Pos2};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct Shot {
    pub view: String,
    pub size: [f32; 2],
    pub scale: f32,
    out: PathBuf,
    steps: VecDeque<String>,
    until: Instant,
    asked: bool,
    at: Pos2,
}

impl Shot {
    pub fn parse(a: &[String]) -> Option<Self> {
        let i = a.iter().position(|x| x == "--shot")?;
        let opt = |n: &str| a.iter().position(|x| x == n).and_then(|i| a.get(i + 1));
        let mut size = if a.get(i + 1)? == "mini" { crate::mini::SIZE } else { crate::MAIN };
        if let Some((w, h)) = opt("--size").and_then(|s| s.split_once('x')) {
            size = [w.parse().ok()?, h.parse().ok()?];
        }
        Some(Self {
            view: a.get(i + 1)?.clone(),
            out: a.get(i + 2)?.into(),
            size,
            scale: opt("--scale").and_then(|s| s.parse().ok()).unwrap_or(1.0),
            steps: opt("--do").map(|s| s.split(';').map(|x| x.trim().to_string()).collect()).unwrap_or_default(),
            until: Instant::now() + Duration::from_millis(1800),
            asked: false,
            at: pos2(-1.0, -1.0),
        })
    }

    pub fn input(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        raw.events.retain(|e| !matches!(e, Event::PointerMoved(_) | Event::PointerGone));
        raw.focused = true;
        for v in raw.viewports.values_mut() {
            v.focused = Some(true);
        }
        ctx.request_repaint();
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        if Instant::now() < self.until || self.asked {
            return;
        }
        self.until = Instant::now() + Duration::from_millis(60);
        let Some(s) = self.steps.pop_front() else {
            self.asked = true;
            let out = self.out.clone();
            ctx.request_screenshot(move |img| {
                save(&out, img);
                std::process::exit(0);
            });
            return;
        };
        let (op, rest) = s.split_once(' ').unwrap_or((&s, ""));
        let n: Vec<f32> = rest.split(' ').filter_map(|x| x.parse().ok()).collect();
        let m = Modifiers::NONE;
        let btn = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: m };
        if matches!(op, "move" | "click" | "down" | "up") && n.len() > 1 {
            self.at = pos2(n[0], n[1]);
            raw.events.push(Event::PointerMoved(self.at));
        }
        match op {
            "click" => {
                self.steps.push_front(format!("up {} {}", self.at.x, self.at.y));
                raw.events.push(btn(self.at, true));
            }
            "down" => raw.events.push(btn(self.at, true)),
            "up" => raw.events.push(btn(self.at, false)),
            "text" => raw.events.push(Event::Text(rest.into())),
            "scroll" => raw.events.push(Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, n.first().copied().unwrap_or(0.0)),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Trackpad,
                modifiers: m,
            }),
            "wait" => self.until = Instant::now() + Duration::from_millis(n.first().map_or(500, |v| *v as u64)),
            "key" => {
                let has = |k: &str| rest.contains(k);
                let m = Modifiers { ctrl: has("Ctrl+"), alt: has("Alt+"), shift: has("Shift+"), command: has("Ctrl+"), ..Default::default() };
                if let Some(key) = Key::from_name(rest.rsplit('+').next().unwrap_or("")) {
                    for pressed in [true, false] {
                        raw.events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: m });
                    }
                }
            }
            _ => {}
        }
    }
}

fn save(p: &Path, img: Arc<egui::ColorImage>) {
    let Ok(f) = std::fs::File::create(p) else { return };
    let [w, h] = [img.width(), img.height()];
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w as u32, h as u32);
    e.set_color(png::ColorType::Rgb);
    let px: Vec<u8> = img.pixels().iter().flat_map(|c| [c.r(), c.g(), c.b()]).collect();
    let _ = e.write_header().and_then(|mut w| w.write_image_data(&px));
}
