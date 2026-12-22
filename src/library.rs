//! 保存済みクリップの一覧・保護・ローテーション・命名。
//!
//! 自分が書いた動画だけを扱うため、MP4 内の uuid ボックスを目印にする。
//! 保存先に他の動画が混ざっていても決して消さない。保護は「読み取り専用」属性。
use crate::config::EventKind;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const META_UUID: [u8; 16] = *b"ApexClip-meta-01";
/// 録画中の一時ファイルの拡張子
pub const PART_EXT: &str = "part";

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Meta {
    /// このクリップに含まれるイベント (発生順・重複なし)
    pub events: Vec<EventKind>,
    pub kills: u32,
    pub duration_s: f32,
}

#[derive(Clone, Debug)]
pub struct Clip {
    pub path: PathBuf,
    pub size: u64,
    pub created: SystemTime,
    pub protected: bool,
    pub meta: Meta,
}

/// ftyp 直後の uuid ボックスから Meta を読む。自分のファイルでなければ None。
pub fn read_meta(path: &Path) -> Option<Meta> {
    let mut f = fs::File::open(path).ok()?;
    let mut h = [0u8; 8];
    f.read_exact(&mut h).ok()?;
    if &h[4..] != b"ftyp" {
        return None;
    }
    let n = u32::from_be_bytes(h[..4].try_into().unwrap()) as usize;
    if !(8..=256).contains(&n) {
        return None;
    }
    let mut skip = vec![0u8; n - 8];
    f.read_exact(&mut skip).ok()?;
    f.read_exact(&mut h).ok()?;
    let n = u32::from_be_bytes(h[..4].try_into().unwrap()) as usize;
    if &h[4..] != b"uuid" || !(24..=65536).contains(&n) {
        return None;
    }
    let mut body = vec![0u8; n - 8];
    f.read_exact(&mut body).ok()?;
    if body[..16] != META_UUID {
        return None;
    }
    let end = body.iter().rposition(|&b| b != 0 && b != b' ').map_or(16, |i| i + 1).max(16);
    Some(serde_json::from_slice(&body[16..end]).unwrap_or_default())
}

/// 既存ファイルの Meta だけを書き換える。
pub fn write_meta(path: &Path, m: &Meta) -> Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    let mut f = fs::OpenOptions::new().write(true).open(path)?;
    f.seek(SeekFrom::Start(crate::mp4::META_AT))?;
    f.write_all(&crate::mp4::meta_box(m))?;
    Ok(())
}

pub fn used(dir: &Path) -> u64 {
    list(dir).iter().map(|c| c.size).sum()
}

pub fn free_space(dir: &Path) -> Option<u64> {
    let mut n = 0;
    let p = windows::core::HSTRING::from(dir.as_os_str());
    unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(&p, Some(&mut n), None, None).ok()? };
    Some(n)
}

/// 新しい順。
pub fn list(dir: &Path) -> Vec<Clip> {
    let mut v: Vec<Clip> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if !path.extension()?.eq_ignore_ascii_case("mp4") {
                return None;
            }
            let m = e.metadata().ok()?;
            if !m.is_file() {
                return None;
            }
            let meta = read_meta(&path)?;
            Some(Clip {
                path,
                size: m.len(),
                created: m.modified().ok()?,
                protected: m.permissions().readonly(),
                meta,
            })
        })
        .collect();
    v.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| b.path.cmp(&a.path)));
    v
}

#[allow(clippy::permissions_set_readonly_false)]
pub fn set_protected(path: &Path, on: bool) -> Result<()> {
    let mut p = fs::metadata(path)?.permissions();
    p.set_readonly(on);
    fs::set_permissions(path, p)?;
    Ok(())
}

/// 1 本削除。保護中・自分以外のファイルは拒否する。
pub fn delete(path: &Path) -> Result<()> {
    if fs::metadata(path)?.permissions().readonly() {
        bail!("protected");
    }
    if read_meta(path).is_none() {
        bail!("not an ApexClip file");
    }
    fs::remove_file(path)?;
    Ok(())
}

/// 合計が上限以下になるまで古い順に削除し、消したパスを返す。
/// 最新の 1 本 (保存した直後のもの) は上限が小さすぎても残す。
pub fn rotate(dir: &Path, max_bytes: u64) -> Vec<PathBuf> {
    let clips = list(dir);
    let mut total: u64 = clips.iter().map(|c| c.size).sum();
    let mut gone = vec![];
    for c in clips.iter().skip(1).rev() {
        if total <= max_bytes {
            break;
        }
        if !c.protected && delete(&c.path).is_ok() {
            total -= c.size;
            gone.push(c.path.clone());
        }
    }
    gone
}

/// 命名規則を展開する (拡張子なし)。date/time は "2026-12-22" / "15-04-05"。
pub fn render_name(tpl: &str, date: &str, time: &str, event: &str, kills: u32) -> String {
    let s = tpl
        .replace("{date}", date)
        .replace("{time}", time)
        .replace("{event}", event)
        .replace("{kills}", &kills.to_string());
    let s: String = s
        .chars()
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .take(120)
        .collect();
    let s = s.trim().trim_end_matches('.').trim_end();
    let stem = s.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit());
    if s.is_empty() || reserved {
        format!("clip_{date}_{time}")
    } else {
        s.to_string()
    }
}

/// 同名があれば " (2)" を付ける。
pub fn unique_path(dir: &Path, stem: &str) -> PathBuf {
    let mut p = dir.join(format!("{stem}.mp4"));
    let mut i = 2;
    while p.exists() {
        p = dir.join(format!("{stem} ({i}).mp4"));
        i += 1;
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("apexclip-test-{}-{n}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }
    fn fake(d: &Path, name: &str, age: u64, size: usize, ours: bool) -> PathBuf {
        let mut b = vec![0, 0, 0, 16];
        b.extend(b"ftypisom\0\0\0\0");
        if ours {
            let j = br#"{"events":["kill"],"kills":3}"#;
            b.extend(((24 + j.len()) as u32).to_be_bytes());
            b.extend(b"uuid");
            b.extend(META_UUID);
            b.extend(j);
        }
        b.resize(size, 0);
        let p = d.join(name);
        fs::write(&p, b).unwrap();
        let f = fs::File::options().write(true).open(&p).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
        p
    }

    #[test]
    fn rotation_only_removes_old_unprotected_own_clips() {
        let d = tmp("rot");
        let foreign = fake(&d, "holiday.mp4", 9999, 5000, false);
        let kept = fake(&d, "a.mp4", 500, 1000, true);
        let old = fake(&d, "b.mp4", 400, 1000, true);
        let mid = fake(&d, "c.mp4", 300, 1000, true);
        let new = fake(&d, "d.mp4", 1, 1000, true);
        set_protected(&kept, true).unwrap();
        assert_eq!(rotate(&d, 3000), vec![old.clone()]);
        assert!(foreign.exists() && kept.exists() && mid.exists() && new.exists() && !old.exists());
        // 上限 0 相当でも最新と保護は残る
        rotate(&d, 1);
        assert!(foreign.exists() && kept.exists() && new.exists() && !mid.exists());
        assert!(delete(&kept).is_err() && delete(&foreign).is_err());
        assert_eq!(list(&d).last().unwrap().meta.kills, 3);
        set_protected(&kept, false).unwrap();
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn names_are_safe() {
        assert_eq!(render_name("{date}_{event}_{kills}k", "D", "T", "キル", 4), "D_キル_4k");
        assert_eq!(render_name(r"..\..\x:{time}", "D", "T", "e", 0), ".._.._x_T");
        assert_eq!(render_name("con", "D", "T", "e", 0), "clip_D_T");
        assert_eq!(render_name(" . ", "D", "T", "e", 0), "clip_D_T");
    }
}
