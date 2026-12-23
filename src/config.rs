//! 設定。UI が書き、エンジンが読む。
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// 画面とファイル名の言語
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    /// Windows の表示言語に合わせる
    #[default]
    Auto,
    Ja,
    En,
}
static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn set_language(l: Language) {
    let en = match l {
        Language::Ja => false,
        Language::En => true,
        // 下位 10 ビットが主言語。0x11 = 日本語
        Language::Auto => unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() & 0x3ff != 0x11 },
    };
    ENGLISH.store(en, Relaxed);
}
/// いまの言語の文を選ぶ。
pub fn tr<T>(ja: T, en: T) -> T {
    if ENGLISH.load(Relaxed) { en } else { ja }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Knock,
    Kill,
    Knocked,
    Killed,
    Champion,
    KillLeader,
    Placement,
    KillCount,
    Voice,
    Manual,
    FullMatch,
}

impl EventKind {
    pub const ALL: [EventKind; 11] = [
        Self::Knock, Self::Kill, Self::Knocked, Self::Killed, Self::Champion, Self::KillLeader,
        Self::Placement, Self::KillCount, Self::Voice, Self::Manual, Self::FullMatch,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Knock => tr("ノック", "Knock"),
            Self::Kill => tr("キル", "Kill"),
            Self::Knocked => tr("ダウン", "Knocked down"),
            Self::Killed => tr("デス", "Death"),
            Self::Champion => tr("チャンピオン", "Champion"),
            Self::KillLeader => tr("キルリーダー", "Kill leader"),
            Self::Placement => tr("順位", "Placement"),
            Self::KillCount => tr("キル数", "Kill count"),
            Self::Voice => tr("ボイス", "Voice"),
            Self::Manual => tr("手動", "Manual"),
            Self::FullMatch => tr("試合", "Match"),
        }
    }
}

pub const MAX_PRE_S: u32 = 180;
pub const MAX_POST_S: u32 = 120;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct EventRule {
    pub enabled: bool,
    /// イベントの何秒前から残すか (0..=MAX_PRE_S)
    pub pre_s: u32,
    /// イベントの何秒後まで残すか (0..=MAX_POST_S)
    pub post_s: u32,
    /// true なら秒数を無視して試合開始から終了までを 1 本で残す
    pub whole_match: bool,
    /// Placement: n 位以上 / KillCount: n キル以上。他のイベントでは未使用
    pub threshold: u32,
}
impl Default for EventRule {
    fn default() -> Self {
        Self { enabled: false, pre_s: 15, post_s: 5, whole_match: false, threshold: 0 }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    /// 720p60 / 8 Mbps
    Light,
    /// 1080p60 / 16 Mbps
    Standard,
    /// ゲームの解像度のまま 60fps / 30 Mbps
    High,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Config {
    pub events: BTreeMap<EventKind, EventRule>,
    pub save_dir: PathBuf,
    /// 使える変数: {date} {time} {event} {kills}
    pub name_template: String,
    /// 0 = 無制限
    pub max_gb: u32,
    /// 例 "F8", "Ctrl+Alt+S"
    pub hotkey_clip: String,
    /// 自動キャプチャの一時停止/再開
    pub hotkey_pause: String,
    pub quality: Quality,
    /// 録画にマイク音声を混ぜる
    pub record_mic: bool,
    /// 声の検出対象と閾値 (dBFS, -60..=0)
    pub voice_mic: bool,
    pub voice_mic_db: f32,
    pub voice_discord: bool,
    pub voice_discord_db: f32,
    /// 保存時に短い音を鳴らす
    pub sound_cue: bool,
    pub autostart: bool,
    pub language: Language,
}

impl Default for Config {
    fn default() -> Self {
        let r = |enabled, pre_s, post_s, threshold| EventRule { enabled, pre_s, post_s, whole_match: false, threshold };
        let videos = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join("Videos");
        Self {
            events: BTreeMap::from([
                (EventKind::Knock, r(true, 15, 5, 0)),
                (EventKind::Kill, r(true, 15, 5, 0)),
                (EventKind::Knocked, r(false, 15, 5, 0)),
                (EventKind::Killed, r(false, 20, 5, 0)),
                (EventKind::Champion, r(true, 60, 15, 0)),
                (EventKind::KillLeader, r(true, 20, 5, 0)),
                (EventKind::Placement, r(false, 60, 5, 3)),
                (EventKind::KillCount, r(false, 60, 5, 5)),
                (EventKind::Voice, r(false, 20, 10, 0)),
                (EventKind::Manual, r(true, 30, 0, 0)),
                (EventKind::FullMatch, EventRule { whole_match: true, ..r(false, 0, 0, 0) }),
            ]),
            save_dir: videos.join("ApexClip"),
            name_template: "{date}_{time}_{event}".into(),
            max_gb: 50,
            hotkey_clip: "F8".into(),
            hotkey_pause: "Ctrl+F8".into(),
            quality: Quality::Standard,
            record_mic: true,
            voice_mic: true,
            voice_mic_db: -18.0,
            voice_discord: true,
            voice_discord_db: -18.0,
            sound_cue: true,
            autostart: false,
            language: Language::Auto,
        }
    }
}

pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("APEXCLIP_DATA") {
        return d.into();
    }
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default().join("ApexClip")
}

impl Config {
    pub fn path() -> PathBuf {
        data_dir().join("config.json")
    }
    /// ファイルがなければ None。読めない・壊れているときは Err。
    pub fn try_load() -> Result<Option<Self>> {
        let b = match std::fs::read(Self::path()) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let mut c: Config = serde_json::from_slice(&b)?;
        c.normalize();
        Ok(Some(c))
    }
    /// 壊れた設定は控えを取り、クリップを消さない安全な既定値 (容量無制限) で始める。
    pub fn load() -> Self {
        match Self::try_load() {
            Ok(Some(c)) => c,
            Ok(None) => Self::default(),
            Err(_) => {
                let _ = std::fs::copy(Self::path(), Self::path().with_extension("bad.json"));
                Self { max_gb: 0, ..Self::default() }
            }
        }
    }
    /// 欠けたイベントを補い、範囲外の値を丸める。
    pub fn normalize(&mut self) {
        // シェル API は / 区切りのパスを受け付けない
        self.save_dir = self.save_dir.to_string_lossy().replace('/', "\\").into();
        for (k, v) in Config::default().events {
            self.events.entry(k).or_insert(v);
        }
        for (k, e) in self.events.iter_mut() {
            e.pre_s = e.pre_s.min(MAX_PRE_S);
            e.post_s = e.post_s.min(MAX_POST_S);
            if *k == EventKind::FullMatch {
                e.whole_match = true;
            }
            if *k == EventKind::Manual {
                e.enabled = true; // 押したのに保存されない、を起こさない
            }
            if e.pre_s + e.post_s == 0 {
                e.pre_s = 5;
            }
        }
    }
    pub fn save(&self) -> Result<()> {
        std::fs::create_dir_all(data_dir())?;
        let tmp = Self::path().with_extension("json.tmp");
        let mut f = std::fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut f, &serde_json::to_vec_pretty(self)?)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(tmp, Self::path())?;
        Ok(())
    }
    pub fn rule(&self, k: EventKind) -> EventRule {
        self.events.get(&k).cloned().unwrap_or_default()
    }
}
