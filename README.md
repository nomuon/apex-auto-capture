# ApexClip

Apex Legends のプレイを、イベントの前後だけ自動で保存する常駐アプリ。

使うだけなら [Releases](https://github.com/nomuon/apex-auto-capture/releases/latest) の `ApexClip.zip` を展開する。

`apexclip.exe` を起動するとトレイに常駐し、Apex のウィンドウを見つけると録画を始める。
設定と一覧は `apexclip-ui.exe` (トレイから開く)。閉じても録画は続く。
表示とファイル名の言語は、設定で日本語と English を選べる (検出できるのは日本語版のゲーム画面のみ)。

ビルド: `pwsh build.ps1` (`dist\` に出る)。`v0.1.0` のようなタグを push すると GitHub Actions が Release を作る。

## アンチチートへの方針

ゲームのプロセスには触れない。以下は設計上の禁止事項で、API 名は `build.ps1` が exe を検査して混入を防ぐ。

- 注入・フック・メモリ読み取り・プロセスを開くこと・ゲームファイルの変更・入力の送信をしない
- 映像は Windows.Graphics.Capture、キーは RegisterHotKey、音は WASAPI のループバックのみ
- 検出は録画した画面の文字を OCR で読むだけ。結果を試合中のプレイヤーに有利な情報として返さない
- ゲーム画面の上に何も重ねない

## 構成

| ファイル | 役割 |
|---|---|
| `src/video.rs` | キャプチャ → GPU で縮小・色変換 → ハードウェア H.264 |
| `src/audio.rs` | PC の音とマイクを混ぜて AAC。Discord は音量メーターだけ読む |
| `src/detect.rs` | 画面の文字からイベントを判定 (日本語 UI) |
| `src/recorder.rs` | RAM のリングバッファと切り出し |
| `src/mp4.rs` | MP4 書き込み。途中で落ちても再生できる |
| `src/library.rs` | 一覧・保護・ローテーション・命名 |
| `src/engine.rs`, `src/main.rs` | 統括・トレイ・ホットキー・UI との通信 |
| `ui/` | 設定と一覧 (別プロセス) |

## 検出の検証・調整

Apex の更新で画面が変わったら、録画をそのまま検出器に流して確かめられる。

```powershell
cmd /c "ffmpeg -v error -i clip.mp4 -vf fps=2 -f rawvideo -pix_fmt gray - | target\release\replay.exe 1920 1080 -v"
```

`-v` で領域ごとに読めた文字が出る。位置は `src/detect.rs` 冒頭の定数で直す。
動作ログは `%APPDATA%\ApexClip\log.txt`。
