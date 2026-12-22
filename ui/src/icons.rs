//! 24x24 の線画アイコン。フォントに頼らないので豆腐にならない。
//! 命令: M x y x y ... = 折れ線 / Z = 直前の折れ線を閉じる / O cx cy r = 円 / D cx cy r = 点 / A cx cy r a0 a1 = 円弧(度)
use eframe::egui::{pos2, Color32, Painter, Pos2, Shape, Stroke, Vec2};

macro_rules! icons {
    ($($n:ident = $d:expr;)*) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum Icon { $($n),* }
        impl Icon {
            fn path(self) -> &'static str { match self { $(Icon::$n => $d),* } }
        }
    };
}

icons! {
    Down = "M 6 9.5 12 15.5 18 9.5";
    Up = "M 6 15 12 9 18 15";
    Lock = "M 5 11 19 11 19 21 5 21 Z M 8 11 8 7.5 A 12 7.5 4 180 360 M 16 7.5 16 11 M 12 15 12 17.5";
    Unlock = "M 5 11 19 11 19 21 5 21 Z M 8 11 8 6 A 12 6 4 180 345";
    Trash = "M 3.5 6 20.5 6 M 9 6 9 3 15 3 15 6 M 5.5 6 6.5 21 17.5 21 18.5 6 M 10 10 10 17 M 14 10 14 17";
    Folder = "M 2.5 19.5 2.5 4.5 9 4.5 11.5 7.5 21.5 7.5 21.5 19.5 Z";
    Play = "M 7 4 19.5 12 7 20 Z";
    Pause = "M 8 4.5 8 19.5 M 16 4.5 16 19.5";
    Clips = "M 3 4 10 4 10 10 3 10 Z M 14 4 21 4 21 10 14 10 Z M 3 14 10 14 10 20 3 20 Z M 14 14 21 14 21 20 14 20 Z";
    Mini = "M 21.5 10 21.5 4.5 2.5 4.5 2.5 19.5 9 19.5 M 13 13.5 21.5 13.5 21.5 19.5 13 19.5 Z";
    Expand = "M 14 3.5 20.5 3.5 20.5 10 M 20.5 3.5 13.5 10.5 M 10 20.5 3.5 20.5 3.5 14 M 3.5 20.5 10.5 13.5";
    Pin = "M 8 3 16 3 M 9.5 3 9.5 10 6 14.5 18 14.5 14.5 10 14.5 3 M 12 14.5 12 21.5";
    Close = "M 5.5 5.5 18.5 18.5 M 18.5 5.5 5.5 18.5";
    Check = "M 4 12.5 9.5 18 20 6.5";
    Plus = "M 12 5 12 19 M 5 12 19 12";
    Minus = "M 5 12 19 12";
    Warn = "M 12 3 22 20.5 2 20.5 Z M 12 9.5 12 14.5 D 12 17.3 1.2";
    Power = "A 12 13 8.5 -55 235 M 12 2.5 12 11.5";
    Wait = "O 12 12 9.5 M 12 6 12 12 16 14.5";
    Rec = "O 12 12 9.5 D 12 12 6.2";
}

pub fn draw(p: &Painter, icon: Icon, center: Pos2, size: f32, color: Color32) {
    let k = size / 24.0;
    let w = (k * 2.0).clamp(1.4, 4.0);
    let o = center - Vec2::splat(size / 2.0);
    let at = |x: f32, y: f32| pos2(o.x + x * k, o.y + y * k);
    let stroke = Stroke::new(w, color);
    let flush = |pts: &mut Vec<Pos2>, closed: bool| {
        if pts.len() > 1 {
            // 端と角を丸める
            for q in pts.iter() {
                p.circle_filled(*q, w / 2.0, color);
            }
            let v = std::mem::take(pts);
            p.add(if closed { Shape::closed_line(v, stroke) } else { Shape::line(v, stroke) });
        }
        pts.clear();
    };
    let mut pts: Vec<Pos2> = vec![];
    let mut op = ' ';
    let mut n: Vec<f32> = vec![];
    for t in icon.path().split_ascii_whitespace() {
        let c = t.chars().next().unwrap_or(' ');
        if c.is_ascii_uppercase() {
            flush(&mut pts, c == 'Z');
            op = c;
            n.clear();
            continue;
        }
        n.push(t.parse().unwrap_or(0.0));
        match (op, n.len()) {
            ('M', 2) => pts.push(at(n[0], n[1])),
            ('O', 3) => {
                p.circle_stroke(at(n[0], n[1]), n[2] * k, stroke);
            }
            ('D', 3) => {
                p.circle_filled(at(n[0], n[1]), n[2] * k, color);
            }
            ('A', 5) => {
                let mut arc = (0..=20)
                    .map(|i| {
                        let a = (n[3] + (n[4] - n[3]) * i as f32 / 20.0).to_radians();
                        at(n[0] + n[2] * a.cos(), n[1] + n[2] * a.sin())
                    })
                    .collect();
                flush(&mut arc, false);
            }
            _ => continue,
        }
        n.clear();
    }
    flush(&mut pts, false);
}
