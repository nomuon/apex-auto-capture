pub mod audio;
pub mod config;
pub mod counter;
pub mod detect;
pub mod engine;
pub mod ipc;
pub mod library;
pub mod mp4;
pub mod ocr;
pub mod recorder;
pub mod video;

/// 各スレッドの先頭で呼ぶ。
pub fn com_init() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
}

/// 設定フォルダの log.txt に 1 行追記する (1MB で作り直し)。
pub fn log(s: &str) {
    use std::io::Write;
    let d = config::data_dir();
    let p = d.join("log.txt");
    let _ = std::fs::create_dir_all(&d);
    if std::fs::metadata(&p).map_or(false, |m| m.len() > 1_000_000) {
        let _ = std::fs::rename(&p, d.join("log.old.txt"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let (d, t) = local_time();
        let _ = writeln!(f, "{d} {t} {s}");
    }
}

/// ("2026-12-22", "15-04-05")
pub fn local_time() -> (String, String) {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    (format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay), format!("{:02}-{:02}-{:02}", t.wHour, t.wMinute, t.wSecond))
}
