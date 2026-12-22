//! UI とエンジンの通信。1 接続 = JSON 1 行の要求 → JSON 1 行の応答。
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};

pub fn pipe_name() -> String {
    std::env::var("APEXCLIP_PIPE").unwrap_or_else(|_| r"\\.\pipe\apexclip".into())
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    /// 状態取得のみ
    Status,
    /// 手動クリップ
    Clip,
    /// 自動キャプチャの一時停止を切り替える
    TogglePause,
    /// config.json を読み直す
    Reload,
    Quit,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Apex が起動していない
    #[default]
    Waiting,
    /// Apex 起動中・試合外 (バッファは回っている)
    Ready,
    InMatch,
    Paused,
    Error,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Status {
    pub state: State,
    /// State::Error のときの短い説明
    pub message: String,
    /// いま遡って保存できる秒数
    pub buffer_s: f32,
    /// クリップ書き込み中
    pub saving: bool,
    /// 直近の音量 (dBFS)。-100 = 無音/未取得
    pub mic_db: f32,
    pub discord_db: f32,
    pub kills: u32,
    /// 最後に保存したファイル
    pub last_clip: Option<String>,
    /// 起動後に保存した本数 (増えたら保存完了とわかる)
    pub saved_count: u32,
    /// 他のアプリが使用中などで登録できなかったホットキー
    pub hotkey_errors: Vec<String>,
}

/// エンジンが起動していなければ Err。
pub fn send(req: &Request) -> Result<Status> {
    let mut tries = 0;
    let mut f = loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(pipe_name()) {
            Ok(f) => break f,
            // ERROR_PIPE_BUSY
            Err(e) if e.raw_os_error() == Some(231) && tries < 20 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(e) => return Err(e.into()),
        }
    };
    let mut line = serde_json::to_string(req)?;
    line.push('\n');
    f.write_all(line.as_bytes())?;
    let mut out = String::new();
    BufReader::new(f).read_line(&mut out)?;
    Ok(serde_json::from_str(&out)?)
}
