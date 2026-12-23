//! 常駐エンジン。トレイアイコン・ホットキー・UI との通信を受け持つ。
#![windows_subsystem = "windows"]
use apexclip::config::{set_language, tr, Config};
use apexclip::engine::{self, Msg, Notice};
use apexclip::ipc::{self, Request, State, Status};
use apexclip::log;
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::FromRawHandle;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Pipes::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, TerminateProcess};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP;
const WM_RELOAD: u32 = WM_APP + 1;
const WM_STATE: u32 = WM_APP + 2;
const WM_CUE: u32 = WM_APP + 3;
const HK_CLIP: i32 = 1;
const HK_PAUSE: i32 = 2;

struct App {
    tx: Sender<Msg>,
    status: Arc<Mutex<Status>>,
    state: State,
    keys: bool,
    icon: HICON,
    taskbar_created: u32,
    core: Option<std::thread::JoinHandle<()>>,
}
thread_local!(static APP: RefCell<Option<App>> = const { RefCell::new(None) });

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // 二重起動なら設定画面を開くだけ
        let name = HSTRING::from(format!("ApexClip-{}", ipc::pipe_name().replace('\\', "_")));
        let m = CreateMutexW(None, true, &name);
        if m.is_err() || GetLastError() == ERROR_ALREADY_EXISTS {
            open_ui();
            return;
        }
        std::panic::set_hook(Box::new(|i| log(&format!("panic: {i}"))));

        let cfg = Config::load();
        set_language(cfg.language);
        let config_ok = Config::try_load().is_ok();
        if !Config::path().exists() {
            let _ = cfg.save();
        }
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: inst.into(), lpszClassName: w!("ApexClipEngine"), ..Default::default() };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), w!("ApexClipEngine"), w!("ApexClip Engine"), WINDOW_STYLE(0), 0, 0, 0, 0, None, None, Some(inst.into()), None)
            .expect("window");
        let h = hwnd.0 as isize;
        let post = move |m: u32, w: usize, l: isize| {
            let _ = PostMessageW(Some(HWND(h as _)), m, WPARAM(w), LPARAM(l));
        };
        let e = engine::start(move |n| match n {
            Notice::State(s, live) => post(WM_STATE, s as usize, live as isize),
            Notice::Saved => post(WM_CUE, 0, 0),
            Notice::Failed => post(WM_CUE, 1, 0),
            Notice::Marked => post(WM_CUE, 2, 0),
        });
        APP.set(Some(App {
            tx: e.tx.clone(),
            status: e.status.clone(),
            state: State::Waiting,
            keys: false,
            icon: HICON::default(),
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            core: Some(e.thread),
        }));
        tray(hwnd, NIM_ADD);
        if config_ok {
            autostart(cfg.autostart);
        }
        let (tx, st) = (e.tx.clone(), e.status.clone());
        std::thread::spawn(move || serve(tx, st, h));
        if std::env::args().all(|a| a != "--background") {
            open_ui();
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        tray(hwnd, NIM_DELETE);
        shutdown();
        log("exit");
        // 保存は済んでいる。通常の終了処理は、残ったスレッドを止めた後に
        // エンコーダーや OCR の DLL が後片付けをして落ちることがあるので通らない
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
}

/// 書きかけのクリップを閉じ終わるまで待つ。
fn shutdown() {
    let t = APP.with_borrow_mut(|a| a.as_mut().and_then(|a| a.tx.send(Msg::Quit).ok().and(a.core.take())));
    if let Some(t) = t {
        let _ = t.join();
    }
}

fn open_ui() {
    let Ok(mut p) = std::env::current_exe() else { return };
    p.set_file_name("apexclip-ui.exe");
    if let Err(e) = std::process::Command::new(&p).spawn() {
        log(&format!("open ui: {e}"));
    }
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let send = |m: Msg| {
        APP.with_borrow(|a| a.as_ref().map(|a| a.tx.send(m).is_ok()));
    };
    match m {
        WM_TRAY => match l.0 as u32 {
            WM_LBUTTONUP => open_ui(),
            WM_RBUTTONUP | WM_CONTEXTMENU => menu(h),
            _ => {}
        },
        WM_COMMAND => match w.0 {
            1 => open_ui(),
            2 => send(Msg::Clip),
            3 => send(Msg::TogglePause),
            4 => {
                let _ = DestroyWindow(h);
            }
            _ => {}
        },
        WM_HOTKEY => match w.0 as i32 {
            HK_CLIP => send(Msg::Clip),
            HK_PAUSE => send(Msg::TogglePause),
            _ => {}
        },
        WM_RELOAD => {
            if let Ok(Some(c)) = Config::try_load() {
                autostart(c.autostart);
                set_language(c.language);
                tray(h, NIM_MODIFY);
            }
            let on = APP.with_borrow(|a| a.as_ref().map_or(false, |a| a.keys));
            if on {
                hotkeys(h, true);
            }
        }
        WM_STATE => {
            let s = [State::Waiting, State::Ready, State::InMatch, State::Paused, State::Error][w.0.min(4)];
            // ゲーム中だけキーを占有する
            let on = l.0 != 0;
            let change = APP.with_borrow_mut(|a| {
                a.as_mut().map_or(false, |a| {
                    a.state = s;
                    std::mem::replace(&mut a.keys, on) != on
                })
            });
            if change {
                hotkeys(h, on);
            }
            tray(h, NIM_MODIFY);
        }
        WM_CUE => cue(w.0),
        WM_DESTROY => PostQuitMessage(0),
        WM_ENDSESSION if w.0 != 0 => {
            shutdown(); // 戻った時点でプロセスが終わりうる
            PostQuitMessage(0);
        }
        _ => {
            if APP.with_borrow(|a| a.as_ref().map_or(false, |a| a.taskbar_created == m)) {
                tray(h, NIM_ADD);
            }
            return DefWindowProcW(h, m, w, l);
        }
    }
    LRESULT(0)
}

unsafe fn menu(h: HWND) {
    let paused = APP.with_borrow(|a| a.as_ref().map_or(false, |a| a.state == State::Paused));
    let Ok(m) = CreatePopupMenu() else { return };
    let _ = AppendMenuW(m, MF_STRING, 1, tr(w!("開く"), w!("Open")));
    let _ = AppendMenuW(m, MF_STRING, 2, tr(w!("今すぐ保存"), w!("Save now")));
    let _ = AppendMenuW(m, MF_STRING, 3, if paused { tr(w!("再開"), w!("Resume auto save")) } else { tr(w!("一時停止"), w!("Pause auto save")) });
    let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
    let _ = AppendMenuW(m, MF_STRING, 4, tr(w!("終了"), w!("Quit")));
    let _ = SetMenuDefaultItem(m, 1, 0);
    let mut p = POINT::default();
    let _ = GetCursorPos(&mut p);
    let _ = SetForegroundWindow(h);
    let _ = TrackPopupMenu(m, TPM_RIGHTBUTTON, p.x, p.y, None, h, None);
    let _ = DestroyMenu(m);
}

unsafe fn tray(h: HWND, op: NOTIFY_ICON_MESSAGE) {
    let s = APP.with_borrow(|a| a.as_ref().map_or(State::Waiting, |a| a.state));
    let icon = make_icon(s);
    let mut d = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: h,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: icon,
        ..Default::default()
    };
    let tip = match s {
        State::Waiting => tr("ApexClip - Apex を待っています", "ApexClip - waiting for Apex"),
        State::Ready => tr("ApexClip - 準備完了", "ApexClip - ready"),
        State::InMatch => tr("ApexClip - 試合中", "ApexClip - in match"),
        State::Paused => tr("ApexClip - 一時停止中", "ApexClip - auto save paused"),
        State::Error => tr("ApexClip - エラー", "ApexClip - error"),
    };
    for (a, b) in d.szTip.iter_mut().zip(tip.encode_utf16()) {
        *a = b;
    }
    let _ = Shell_NotifyIconW(op, &d);
    let old = APP.with_borrow_mut(|a| a.as_mut().map(|a| std::mem::replace(&mut a.icon, icon)));
    if let Some(o) = old {
        if !o.is_invalid() {
            let _ = DestroyIcon(o);
        }
    }
}

const N: i32 = 32;
/// 状態は形でも区別する: 待機=輪, 準備=輪+再生, 試合中=塗り, 停止=二本線, エラー=斜線
fn icon_pixels(s: State) -> Vec<u32> {
    let (r, g, b) = match s {
        State::Waiting => (150, 156, 168),
        State::Ready => (86, 214, 170),
        State::InMatch => (255, 92, 72),
        State::Paused => (240, 190, 80),
        State::Error => (255, 92, 72),
    };
    let mut px = vec![0u32; (N * N) as usize];
    for y in 0..N {
        for x in 0..N {
            let mut a = 0;
            for (ox, oy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let (dx, dy) = (x as f32 + ox - 16., y as f32 + oy - 16.);
                let d = (dx * dx + dy * dy).sqrt();
                // アプリのアイコンと同じ照準の形
                let tick = dx.abs().min(dy.abs()) < 1.6 && (12.0..=15.9).contains(&dx.abs().max(dy.abs()));
                let ring = tick || (10.0..=13.2).contains(&d);
                let inner = match s {
                    State::Waiting => false,
                    State::Ready => (-4.0..=6.5).contains(&dx) && dy.abs() < (6.5 - dx) * 0.58, // 再生マーク
                    State::InMatch => d < 7.5,
                    State::Paused => (2.0..=5.0).contains(&dx.abs()) && dy.abs() < 6.,
                    State::Error => (dx + dy).abs() < 3. && d < 11.,
                };
                a += (ring || inner) as u32;
            }
            let a = a * 255 / 4;
            let p = |c: u32| c * a / 255;
            px[(y * N + x) as usize] = a << 24 | p(r) << 16 | p(g) << 8 | p(b);
        }
    }
    px
}

unsafe fn make_icon(s: State) -> HICON {
    let px = icon_pixels(s);
    let color = CreateBitmap(N, N, 1, 32, Some(px.as_ptr() as _));
    let mask = CreateBitmap(N, N, 1, 1, Some([0u8; 128].as_ptr() as _));
    let i = ICONINFO { fIcon: true.into(), hbmColor: color, hbmMask: mask, ..Default::default() };
    let icon = CreateIconIndirect(&i).unwrap_or_default();
    let _ = DeleteObject(color.into());
    let _ = DeleteObject(mask.into());
    icon
}

fn parse_hotkey(s: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut m = MOD_NOREPEAT;
    let mut vk = None;
    for p in s.split('+').map(|p| p.trim().to_ascii_uppercase()) {
        match p.as_str() {
            "CTRL" => m |= MOD_CONTROL,
            "ALT" => m |= MOD_ALT,
            "SHIFT" => m |= MOD_SHIFT,
            "WIN" => m |= MOD_WIN,
            k => {
                let named = [
                    ("SPACE", VK_SPACE), ("INSERT", VK_INSERT), ("DELETE", VK_DELETE), ("HOME", VK_HOME), ("END", VK_END),
                    ("PAGEUP", VK_PRIOR), ("PAGEDOWN", VK_NEXT), ("PAUSE", VK_PAUSE), ("SCROLLLOCK", VK_SCROLL),
                    ("UP", VK_UP), ("DOWN", VK_DOWN), ("LEFT", VK_LEFT), ("RIGHT", VK_RIGHT), ("TAB", VK_TAB),
                ];
                vk = if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() {
                    Some(k.as_bytes()[0] as u32)
                } else if let Some(n) = k.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)) {
                    Some(VK_F1.0 as u32 + n - 1)
                } else {
                    named.iter().find(|n| n.0 == k).map(|n| n.1 .0 as u32)
                };
                vk?;
            }
        }
    }
    Some((m, vk?))
}

unsafe fn hotkeys(h: HWND, on: bool) {
    let c = Config::load();
    let mut bad = vec![];
    // 2 つのキーを入れ替えた場合に備え、先に両方外す
    for id in [HK_CLIP, HK_PAUSE] {
        let _ = UnregisterHotKey(Some(h), id);
    }
    for (id, k) in [(HK_CLIP, &c.hotkey_clip), (HK_PAUSE, &c.hotkey_pause)] {
        if on && !k.is_empty() {
            let ok = parse_hotkey(k).map_or(false, |(m, vk)| RegisterHotKey(Some(h), id, m, vk).is_ok());
            if !ok {
                log(&format!("hotkey {k} is unavailable"));
                bad.push(k.clone());
            }
        }
    }
    APP.with_borrow(|a| a.as_ref().map(|a| a.status.lock().unwrap().hotkey_errors = bad));
}

/// 0 = 保存完了 (高い 2 音)、1 = 失敗 (低い音)、2 = 受け付けた (同じ高さの 2 音)。小さな音量で 0.15 秒。
fn cue(kind: usize) {
    static WAV: OnceLock<[Vec<u8>; 3]> = OnceLock::new();
    let w = WAV.get_or_init(|| {
        [[1320., 1760.], [330., 262.], [1320., 1320.]].map(|tones| {
            let n = 7200usize;
            let mut v = vec![];
            v.extend(b"RIFF");
            v.extend((36 + n as u32 * 2).to_le_bytes());
            v.extend(b"WAVEfmt ");
            v.extend(16u32.to_le_bytes());
            v.extend([1, 0, 1, 0]);
            v.extend(48_000u32.to_le_bytes());
            v.extend(96_000u32.to_le_bytes());
            v.extend([2, 0, 16, 0]);
            v.extend(b"data");
            v.extend((n as u32 * 2).to_le_bytes());
            for i in 0..n {
                let half = n / 2;
                let k = (i % half) as f32 / half as f32;
                let env = (k * 20.).min(1.) * (1. - k);
                let s = (i as f32 / 48_000. * tones[i / half] * std::f32::consts::TAU).sin() * env * 0.12;
                v.extend(((s * 32767.) as i16).to_le_bytes());
            }
            v
        })
    });
    unsafe {
        let _ = PlaySoundW(PCWSTR(w[kind.min(2)].as_ptr() as _), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
}

fn autostart(on: bool) {
    // 検証用の環境では本物の設定を触らない
    if std::env::var_os("APEXCLIP_DATA").is_some() {
        return;
    }
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    unsafe {
        if on {
            let Ok(p) = std::env::current_exe() else { return };
            let v: Vec<u16> = format!("\"{}\" --background\0", p.display()).encode_utf16().collect();
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, key, w!("ApexClip"), REG_SZ.0, Some(v.as_ptr() as _), v.len() as u32 * 2);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, key, w!("ApexClip"));
        }
    }
}

fn serve(tx: Sender<Msg>, st: Arc<Mutex<Status>>, hwnd: isize) {
    let name = HSTRING::from(ipc::pipe_name());
    loop {
        let p = unsafe {
            CreateNamedPipeW(
                &name,
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                4096,
                4096,
                0,
                None,
            )
        };
        if p.is_invalid() {
            log("pipe unavailable");
            std::thread::sleep(std::time::Duration::from_secs(5));
            continue;
        }
        unsafe {
            if ConnectNamedPipe(p, None).is_err() && GetLastError() != ERROR_PIPE_CONNECTED {
                let _ = CloseHandle(p);
                continue;
            }
        }
        let h = p.0 as isize;
        let (tx, st) = (tx.clone(), st.clone());
        std::thread::spawn(move || {
            let f = unsafe { std::fs::File::from_raw_handle(h as _) };
            let mut line = String::new();
            let mut r = BufReader::new(std::io::Read::take(&f, 4096));
            if r.read_line(&mut line).is_err() {
                return;
            }
            let post = |m| unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as _)), m, WPARAM(4), LPARAM(0));
            };
            match serde_json::from_str(&line) {
                Ok(Request::Status) => {}
                Ok(Request::Clip) => drop(tx.send(Msg::Clip)),
                Ok(Request::TogglePause) => drop(tx.send(Msg::TogglePause)),
                Ok(Request::Reload) => {
                    drop(tx.send(Msg::Reload));
                    post(WM_RELOAD);
                }
                Ok(Request::Quit) => post(WM_COMMAND),
                Err(_) => return,
            }
            let mut out = serde_json::to_string(&*st.lock().unwrap()).unwrap_or_default();
            out.push('\n');
            let _ = (&f).write_all(out.as_bytes());
            unsafe {
                let _ = windows::Win32::Storage::FileSystem::FlushFileBuffers(HANDLE(h as _));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hotkeys_parse() {
        assert_eq!(parse_hotkey("F8"), Some((MOD_NOREPEAT, 0x77)));
        assert_eq!(parse_hotkey("Ctrl+Alt+S"), Some((MOD_NOREPEAT | MOD_CONTROL | MOD_ALT, 0x53)));
        assert_eq!(parse_hotkey("Ctrl+"), None);
        assert_eq!(parse_hotkey("Foo"), None);
        assert_eq!(parse_hotkey(""), None);
    }
}
