//! エンジンとの通信、クリップ一覧の読み込み、サムネイル。すべて裏のスレッドで行う。
use crate::win;
use apexclip::ipc::{self, Request, Status};
use apexclip::library::{self, Clip};
use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

/// None = まだ一度も問い合わせていない
pub type Link = Option<Result<Status, ()>>;

pub struct Engine {
    tx: Sender<Request>,
    link: Arc<Mutex<Link>>,
    /// 音量メーターが見えているときだけ、音量の変化で再描画する
    pub meters: Arc<AtomicBool>,
}

/// 見た目に影響する値だけに丸める。同じなら再描画しない。
fn coarse(s: &Link, meters: bool) -> Link {
    let mut s = s.clone();
    if let Some(Ok(s)) = &mut s {
        s.buffer_s = s.buffer_s.floor();
        if meters {
            s.mic_db = s.mic_db.round();
            s.discord_db = s.discord_db.round();
        } else {
            s.mic_db = 0.0;
            s.discord_db = 0.0;
        }
    }
    s
}

impl Engine {
    pub fn start(ctx: Context) -> Self {
        let (tx, rx) = channel::<Request>();
        let link: Arc<Mutex<Link>> = Default::default();
        let meters = Arc::new(AtomicBool::new(false));
        let (l, m) = (link.clone(), meters.clone());
        std::thread::spawn(move || {
            let mut wait = Duration::ZERO;
            loop {
                let req = match rx.recv_timeout(wait) {
                    Ok(r) => r,
                    Err(RecvTimeoutError::Timeout) => Request::Status,
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                if req == Request::Status && l.lock().unwrap().is_some() && !win::visible() {
                    wait = Duration::from_millis(500);
                    continue;
                }
                let new = Some(ipc::send(&req).map_err(|_| ()));
                wait = Duration::from_millis(if matches!(new, Some(Ok(_))) { 200 } else { 700 });
                let mut cur = l.lock().unwrap();
                let m = m.load(Ordering::Relaxed);
                let changed = coarse(&cur, m) != coarse(&new, m);
                *cur = new;
                drop(cur);
                if changed {
                    ctx.request_repaint();
                }
            }
        });
        Self { tx, link, meters }
    }
    pub fn send(&self, r: Request) {
        let _ = self.tx.send(r);
    }
    pub fn link(&self) -> Link {
        self.link.lock().unwrap().clone()
    }
}

/// 同じフォルダの apexclip.exe を起動する。
pub fn launch() -> bool {
    std::env::current_exe()
        .ok()
        .map(|p| p.with_file_name("apexclip.exe"))
        .is_some_and(|p| std::process::Command::new(p).spawn().is_ok())
}

pub struct Library {
    tx: Sender<PathBuf>,
    rx: Receiver<Vec<Clip>>,
    pub clips: Vec<Clip>,
    pub loaded: bool,
}

impl Library {
    pub fn start(ctx: Context) -> Self {
        let (tx, q) = channel::<PathBuf>();
        let (out, rx) = channel();
        std::thread::spawn(move || {
            while let Ok(mut d) = q.recv() {
                while let Ok(n) = q.try_recv() {
                    d = n;
                }
                if out.send(library::list(&d)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Self { tx, rx, clips: vec![], loaded: false }
    }
    pub fn refresh(&self, dir: &Path) {
        let _ = self.tx.send(dir.into());
    }
    pub fn poll(&mut self) {
        while let Ok(v) = self.rx.try_recv() {
            self.clips = v;
            self.loaded = true;
        }
    }
    pub fn used(&self) -> (u64, u64) {
        let sum = |p: bool| self.clips.iter().filter(|c| c.protected || !p).map(|c| c.size).sum();
        (sum(false), sum(true))
    }
}

type Key = (PathBuf, SystemTime);
#[derive(Default)]
struct Queue {
    want: Mutex<Vec<Key>>,
    /// 取り出したが結果がまだ届いていないもの (二重に読まないため)
    busy: Mutex<Option<Key>>,
    wake: Condvar,
}

pub struct Thumbs {
    q: Arc<Queue>,
    rx: Receiver<(Key, Option<ColorImage>)>,
    /// 値の None = サムネイルなし。u64 は最後に使ったフレーム
    cache: HashMap<Key, (Option<TextureHandle>, u64)>,
    want: Vec<Key>,
    frame: u64,
}

const CACHE: usize = 120;

impl Thumbs {
    pub fn start(ctx: Context) -> Self {
        let q: Arc<Queue> = Default::default();
        let (tx, rx) = channel();
        let q2 = q.clone();
        win::com_thread(move || loop {
            let key = {
                let mut w = q2.want.lock().unwrap();
                while w.is_empty() {
                    w = q2.wake.wait(w).unwrap();
                }
                let k = w.remove(0);
                *q2.busy.lock().unwrap() = Some(k.clone());
                k
            };
            let img = win::thumbnail(&key.0, 480, 270).map(|(s, px)| ColorImage::from_rgba_premultiplied(s, &px));
            if tx.send((key, img)).is_err() {
                return;
            }
            ctx.request_repaint();
        });
        Self { q, rx, cache: HashMap::new(), want: vec![], frame: 0 }
    }
    pub fn begin(&mut self, ctx: &Context) {
        self.frame += 1;
        while let Ok((k, img)) = self.rx.try_recv() {
            self.q.busy.lock().unwrap().take_if(|b| *b == k);
            let t = img.map(|i| ctx.load_texture("thumb", i, TextureOptions::LINEAR));
            self.cache.insert(k, (t, self.frame));
        }
        while self.cache.len() > CACHE {
            let Some(old) = self.cache.iter().min_by_key(|(_, v)| v.1).map(|(k, _)| k.clone()) else { break };
            self.cache.remove(&old);
        }
    }
    /// ミニ表示の間は一覧の画像を手放す
    pub fn clear(&mut self) {
        self.cache.clear();
    }
    pub fn get(&mut self, c: &Clip) -> Option<TextureHandle> {
        let k = (c.path.clone(), c.created);
        if let Some(e) = self.cache.get_mut(&k) {
            e.1 = self.frame;
            return e.0.clone();
        }
        self.want.push(k);
        None
    }
    /// いま見えているものだけを要求する。スクロールで通り過ぎた分は捨てる。
    pub fn end(&mut self) {
        let mut w = self.q.want.lock().unwrap();
        let busy = self.q.busy.lock().unwrap().clone();
        self.want.retain(|k| Some(k) != busy.as_ref());
        if *w != self.want {
            w.clear();
            w.append(&mut self.want);
            self.q.wake.notify_one();
        }
        self.want.clear();
    }
}
