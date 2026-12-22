//! Win32 の薄い包み。COM を使う処理は呼び出しごとに専用スレッドで行い、UI を止めない。
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::SystemTime;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
use windows::Win32::System::Com::*;
use windows::Win32::System::Memory::{CreateFileMappingW, MapViewOfFile, FILE_MAP_READ, PAGE_READONLY};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const TITLE: &str = "ApexClip";
/// winit が使うウィンドウクラス名。エンジン側の隠しウィンドウと取り違えないために使う。
const CLASS: PCWSTR = w!("Window Class");

static HWND_: AtomicIsize = AtomicIsize::new(0);

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}

fn find() -> Option<HWND> {
    unsafe { FindWindowW(CLASS, &HSTRING::from(TITLE)) }.ok().filter(|h| !h.is_invalid())
}

/// 先に起動しているものがあれば前面に出して true。
pub fn focus_existing() -> bool {
    unsafe {
        // ハンドルはプロセス終了まで持ち続ける
        let first = CreateMutexW(None, false, w!("Local\\ApexClip.UI")).is_ok() && GetLastError() != ERROR_ALREADY_EXISTS;
        if first {
            return false;
        }
        for _ in 0..30 {
            if let Some(h) = find() {
                if IsIconic(h).as_bool() {
                    let _ = ShowWindow(h, SW_RESTORE);
                }
                let _ = SetForegroundWindow(h);
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        true
    }
}

/// 自分のウィンドウ。見つかるまで None。
pub fn hwnd() -> Option<HWND> {
    let h = HWND_.load(Ordering::Relaxed);
    if h != 0 {
        return Some(HWND(h as _));
    }
    let mut cur = None;
    unsafe {
        while let Ok(h) = FindWindowExW(None, cur, CLASS, &HSTRING::from(TITLE)) {
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid == GetCurrentProcessId() {
                HWND_.store(h.0 as isize, Ordering::Relaxed);
                return Some(h);
            }
            cur = Some(h);
        }
    }
    None
}

/// 画面書き出し中。隠れたウィンドウでも動かし、外のアプリは起動しない。
pub static SHOT: AtomicBool = AtomicBool::new(false);

pub fn shot() -> bool {
    SHOT.load(Ordering::Relaxed)
}

pub fn visible() -> bool {
    shot() || hwnd().is_some_and(|h| unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() })
}

/// タイトルバーを背景と同じ色にする (Windows 11。10 では無視される)。
pub fn tint_caption(c: eframe::egui::Color32) {
    if let Some(h) = hwnd() {
        let v = COLORREF(c.r() as u32 | (c.g() as u32) << 8 | (c.b() as u32) << 16);
        unsafe {
            let _ = DwmSetWindowAttribute(h, DWMWA_CAPTION_COLOR, &v as *const _ as _, 4);
        }
    }
}

/// ミニ表示はクリックしてもゲームからフォーカスを奪わない。winit が書き戻すので毎フレーム確認する。
pub fn set_no_activate(on: bool) {
    if let Some(h) = hwnd() {
        unsafe {
            let cur = GetWindowLongPtrW(h, GWL_EXSTYLE);
            let bit = WS_EX_NOACTIVATE.0 as isize;
            let new = if on { cur | bit } else { cur & !bit };
            if new != cur {
                SetWindowLongPtrW(h, GWL_EXSTYLE, new);
            }
        }
    }
}

static GRAB: Mutex<(i32, i32)> = Mutex::new((0, 0));

/// ミニ表示をつかんで動かす。OS の移動ループはフォーカスを取らない窓では効かないので自前で追う。
pub fn drag_window(begin: bool) {
    let Some(h) = hwnd() else { return };
    unsafe {
        let (mut c, mut r) = (POINT::default(), RECT::default());
        if GetCursorPos(&mut c).is_err() || GetWindowRect(h, &mut r).is_err() {
            return;
        }
        let mut g = GRAB.lock().unwrap();
        if begin {
            *g = (c.x - r.left, c.y - r.top);
        } else {
            let _ = SetWindowPos(h, None, c.x - g.0, c.y - g.1, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

/// 読み取り専用で割り当てたファイル。フォント (計 30 MB 超) の触れた部分だけがメモリに載る。
pub struct Mapped(*const u8, usize);
// 読み取り専用で、プロセス終了まで解放しない
unsafe impl Send for Mapped {}
unsafe impl Sync for Mapped {}
impl AsRef<[u8]> for Mapped {
    fn as_ref(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.0, self.1) }
    }
}
pub fn map_file(p: &Path) -> Option<Mapped> {
    let f = std::fs::File::open(p).ok()?;
    let n = f.metadata().ok()?.len() as usize;
    unsafe {
        let m = CreateFileMappingW(HANDLE(f.as_raw_handle()), None, PAGE_READONLY, 0, 0, None).ok()?;
        let v = MapViewOfFile(m, FILE_MAP_READ, 0, 0, 0);
        let _ = CloseHandle(m);
        (!v.Value.is_null()).then_some(Mapped(v.Value as _, n))
    }
}

/// 保存してあった位置がどのモニターにも掛かっていなければ false。座標は論理座標。
pub fn on_screen(x: f32, y: f32, w: f32, h: f32) -> bool {
    unsafe {
        let k = GetDpiForSystem() as f32 / 96.0;
        let r = RECT {
            left: ((x + 40.0) * k) as i32,
            top: (y * k) as i32,
            right: ((x + w - 40.0) * k) as i32,
            bottom: ((y + h.min(40.0)) * k) as i32,
        };
        !MonitorFromRect(&r, MONITOR_DEFAULTTONULL).is_invalid()
    }
}

fn com<R>(f: impl FnOnce() -> R) -> R {
    unsafe {
        let ok = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok();
        let r = f();
        if ok {
            CoUninitialize();
        }
        r
    }
}

/// 既定のアプリで開く。
pub fn open(p: &Path) {
    if shot() {
        return;
    }
    let p = wide(p);
    std::thread::spawn(move || {
        com(|| unsafe { ShellExecuteW(None, w!("open"), PCWSTR(p.as_ptr()), None, None, SW_SHOWNORMAL) });
    });
}

/// エクスプローラーで選択した状態で見せる。
pub fn reveal(p: &Path) {
    if shot() {
        return;
    }
    let p = wide(p);
    std::thread::spawn(move || {
        com(|| unsafe {
            let id = ILCreateFromPathW(PCWSTR(p.as_ptr()));
            if !id.is_null() {
                let _ = SHOpenFolderAndSelectItems(id, None, 0);
                ILFree(Some(id));
            }
        });
    });
}

pub fn pick_folder(start: &Path, done: impl FnOnce(PathBuf) + Send + 'static) {
    if shot() {
        return;
    }
    let start = wide(start);
    let owner = hwnd().map(|h| h.0 as isize);
    std::thread::spawn(move || {
        let r = com(|| unsafe {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            d.SetOptions(d.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
            if let Ok(i) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(start.as_ptr()), None) {
                let _ = d.SetFolder(&i);
            }
            d.Show(owner.map(|h| HWND(h as _)))?;
            let s = d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = s.to_string().unwrap_or_default();
            CoTaskMemFree(Some(s.0 as _));
            windows::core::Result::Ok(PathBuf::from(path))
        });
        if let Ok(p) = r {
            if !p.as_os_str().is_empty() {
                done(p);
            }
        }
    });
}

/// COM 初期化済みのスレッドを 1 本立てる。
pub fn com_thread(f: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || com(f));
}

/// シェルのサムネイル (RGBA)。com_thread の中から呼ぶ。
pub fn thumbnail(p: &Path, w: i32, h: i32) -> Option<([usize; 2], Vec<u8>)> {
    let p = wide(p);
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(p.as_ptr()), None).ok()?;
        let bmp = f.GetImage(SIZE { cx: w, cy: h }, SIIGBF_THUMBNAILONLY | SIIGBF_RESIZETOFIT).ok()?;
        let r = pixels(bmp);
        let _ = DeleteObject(bmp.into());
        r
    }
}

unsafe fn pixels(bmp: HBITMAP) -> Option<([usize; 2], Vec<u8>)> {
    let mut b = BITMAP::default();
    if GetObjectW(bmp.into(), size_of::<BITMAP>() as i32, Some(&mut b as *mut _ as _)) == 0 {
        return None;
    }
    let (w, h) = (b.bmWidth, b.bmHeight.abs());
    if w <= 0 || h <= 0 || w > 4096 || h > 4096 {
        return None;
    }
    let mut bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut px = vec![0u8; (w * h * 4) as usize];
    let dc = CreateCompatibleDC(None);
    let n = GetDIBits(dc, bmp, 0, h as u32, Some(px.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
    let _ = DeleteDC(dc);
    if n == 0 {
        return None;
    }
    for c in px.chunks_exact_mut(4) {
        c.swap(0, 2);
        c[3] = 255;
    }
    Some(([w as usize, h as usize], px))
}

/// (1970-01-01 からのローカル日数, 時, 分, 秒)
pub fn local(t: SystemTime) -> (i64, u32, u32, u32) {
    let d = t.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    let ft = (d.as_secs() + 11_644_473_600) * 10_000_000;
    let u = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
    let mut l = u;
    unsafe {
        let _ = FileTimeToLocalFileTime(&u, &mut l);
    }
    let s = (((l.dwHighDateTime as u64) << 32 | l.dwLowDateTime as u64) / 10_000_000) as i64 - 11_644_473_600;
    let r = s.rem_euclid(86400) as u32;
    (s.div_euclid(86400), r / 3600, r / 60 % 60, r % 60)
}

/// 1970-01-01 からの日数 → (年, 月, 日)
pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (m <= 2) as i64, m as u32, (doy - (153 * mp + 2) / 5 + 1) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(19_782), (2024, 2, 29));
        assert_eq!(civil(20_809), (2026, 12, 22));
    }
}
