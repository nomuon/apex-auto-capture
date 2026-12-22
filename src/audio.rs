//! PC の音 (ゲーム + VC) とマイクを 1 本に混ぜて AAC にする。
//!
//! Discord の音量は、Windows の音量ミキサーと同じメーター値を読むだけ。
use crate::mp4::{Packet, Ticks, TICKS};
use anyhow::{anyhow, Result};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::core::Interface;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

const RATE: i64 = 48_000;
const FRAME: usize = 1024;
/// 音源の到着遅れを待つ時間
const LATENCY: i64 = RATE / 5;

/// 映像と共通の時計 (100ns)。
pub fn now() -> Ticks {
    let (mut c, mut f) = (0, 1);
    unsafe {
        let _ = QueryPerformanceCounter(&mut c);
        let _ = QueryPerformanceFrequency(&mut f);
    }
    (c as i128 * TICKS as i128 / f as i128) as i64
}
fn to_samples(t: Ticks) -> i64 {
    (t as i128 * RATE as i128 / TICKS as i128) as i64
}

/// dBFS * 10 で共有する音量計
pub struct Meter(AtomicI32);
impl Default for Meter {
    fn default() -> Self {
        Self(AtomicI32::new(-1000))
    }
}
impl Meter {
    fn set(&self, peak: f32) {
        self.0.store((20. * peak.max(1e-5).log10() * 10.) as i32, Relaxed);
    }
    pub fn db(&self) -> f32 {
        self.0.load(Relaxed) as f32 / 10.
    }
}

/// 絶対サンプル位置に並べた音声キュー。
#[derive(Default)]
struct Track {
    q: VecDeque<[f32; 2]>,
    /// q[0] の位置
    head: i64,
}
impl Track {
    fn write(&mut self, at: i64, s: &[[f32; 2]]) {
        let end = self.head + self.q.len() as i64;
        // 小さな揺れは無視して連続とみなし、20ms 以上ずれたら合わせ直す
        let at = if (at - end).abs() < RATE / 50 { end } else { at };
        if at > end {
            if at - end > RATE * 2 || self.q.is_empty() {
                self.q.clear();
                self.head = at;
            } else {
                self.q.extend(std::iter::repeat_n([0.; 2], (at - end) as usize));
            }
        }
        let skip = (end - at).clamp(0, s.len() as i64) as usize;
        let skip = if at < end { skip } else { 0 };
        self.q.extend(&s[skip..]);
    }
    /// [at, at + FRAME) を out に加算する。
    fn mix(&mut self, at: i64, out: &mut [[f32; 2]; FRAME]) {
        while self.head < at && self.q.pop_front().is_some() {
            self.head += 1;
        }
        if self.q.is_empty() {
            return;
        }
        let off = (self.head - at).max(0) as usize;
        for (o, s) in out.iter_mut().skip(off).zip(&self.q) {
            o[0] += s[0];
            o[1] += s[1];
        }
    }
}

pub struct Audio {
    stop: Arc<AtomicBool>,
    pub mic: Arc<Meter>,
    pub discord: Arc<Meter>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

pub struct Options {
    /// マイクを録画に混ぜる
    pub mix_mic: bool,
    /// マイクを開く (録画または声の検出に使う場合)
    pub open_mic: bool,
    pub meter_discord: bool,
}

impl Audio {
    pub fn start(o: Options, out: impl Fn(Packet) + Send + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let mic = Arc::new(Meter::default());
        let discord = Arc::new(Meter::default());
        let desk = Arc::new(Mutex::new(Track::default()));
        let mict = Arc::new(Mutex::new(Track::default()));
        let mut threads = vec![];
        let mut spawn = |name: &str, f: Box<dyn FnOnce() + Send>| {
            threads.push(std::thread::Builder::new().name(name.into()).spawn(f).expect("thread"));
        };
        {
            let (s, t) = (stop.clone(), desk.clone());
            spawn("audio-out", Box::new(move || capture_forever(false, &s, Some(&t), None)));
        }
        if o.open_mic {
            let (s, t, m) = (stop.clone(), mict.clone(), mic.clone());
            let mix = o.mix_mic;
            spawn("audio-mic", Box::new(move || capture_forever(true, &s, mix.then_some(&*t), Some(&m))));
        }
        if o.meter_discord {
            let (s, m) = (stop.clone(), discord.clone());
            spawn("discord", Box::new(move || {
                crate::com_init();
                while !s.load(Relaxed) {
                    let _ = discord_meter(&s, &m);
                    m.set(0.);
                    std::thread::sleep(Duration::from_millis(500));
                }
            }));
        }
        {
            let s = stop.clone();
            spawn("audio-mix", Box::new(move || {
                crate::com_init();
                while !s.load(Relaxed) {
                    if let Err(e) = mix_loop(&s, &desk, &mict, &out) {
                        crate::log(&format!("audio encoder: {e:#}"));
                        std::thread::sleep(Duration::from_secs(1));
                    }
                }
            }));
        }
        Self { stop, mic, discord, threads }
    }
}
impl Drop for Audio {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

/// デバイスの抜き差しや既定の変更があれば開き直す。
fn capture_forever(mic: bool, stop: &AtomicBool, to: Option<&Mutex<Track>>, meter: Option<&Meter>) {
    crate::com_init();
    while !stop.load(Relaxed) {
        let _ = capture(mic, stop, to, meter);
        if let Some(m) = meter {
            m.set(0.);
        }
        for _ in 0..10 {
            if !stop.load(Relaxed) {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

fn enumerator() -> Result<IMMDeviceEnumerator> {
    Ok(unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? })
}
fn default_device(mic: bool) -> Result<(IMMDevice, String)> {
    unsafe {
        let d = enumerator()?.GetDefaultAudioEndpoint(if mic { eCapture } else { eRender }, eConsole)?;
        let id = d.GetId()?;
        let s = id.to_string().unwrap_or_default();
        CoTaskMemFree(Some(id.0 as _));
        Ok((d, s))
    }
}

fn capture(mic: bool, stop: &AtomicBool, to: Option<&Mutex<Track>>, meter: Option<&Meter>) -> Result<()> {
    unsafe {
        let (dev, id) = default_device(mic)?;
        let c: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
        let f = WAVEFORMATEX {
            wFormatTag: 3, // IEEE float
            nChannels: 2,
            nSamplesPerSec: RATE as u32,
            nAvgBytesPerSec: RATE as u32 * 8,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        let mut flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        if !mic {
            flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
        }
        c.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, TICKS / 5, 0, &f, None)?;
        let cap: IAudioCaptureClient = c.GetService()?;
        c.Start()?;
        let mut check = now() + 2 * TICKS;
        while !stop.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(20));
            let mut peak = 0f32;
            while cap.GetNextPacketSize()? > 0 {
                let (mut p, mut n, mut fl, mut qpc) = (std::ptr::null_mut(), 0, 0, 0u64);
                cap.GetBuffer(&mut p, &mut n, &mut fl, None, Some(&mut qpc))?;
                if fl & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 == 0 && n > 0 {
                    let s = std::slice::from_raw_parts(p as *const [f32; 2], n as usize);
                    peak = s.iter().fold(peak, |a, v| a.max(v[0].abs()).max(v[1].abs()));
                    if let Some(t) = to {
                        t.lock().unwrap().write(to_samples(qpc as i64), s);
                    }
                }
                cap.ReleaseBuffer(n)?;
            }
            if let Some(m) = meter {
                m.set(peak);
            }
            if now() > check {
                check = now() + 2 * TICKS;
                if default_device(mic)?.1 != id {
                    break;
                }
            }
        }
        let _ = c.Stop();
        Ok(())
    }
}

/// 既定の出力デバイスにある Discord の音声セッションのメーターを読む。
fn discord_meter(stop: &AtomicBool, m: &Meter) -> Result<()> {
    unsafe {
        while !stop.load(Relaxed) {
            let mut meters: Vec<IAudioMeterInformation> = vec![];
            let all = enumerator()?.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            for d in 0..all.GetCount()? {
                let Ok(mgr) = all.Item(d)?.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
                let list = mgr.GetSessionEnumerator()?;
                for i in 0..list.GetCount()? {
                    let c: IAudioSessionControl2 = list.GetSession(i)?.cast()?;
                    // 識別子に実行ファイルのパスが含まれるので、プロセスを開かずに済む
                    let id = c.GetSessionIdentifier()?;
                    let s = id.to_string().unwrap_or_default().to_ascii_lowercase();
                    CoTaskMemFree(Some(id.0 as _));
                    if s.contains("\\discord") {
                        meters.push(c.cast()?);
                    }
                }
            }
            // 通話の開始・終了に追従するため数秒ごとに列挙し直す
            for _ in 0..100 {
                if stop.load(Relaxed) {
                    return Ok(());
                }
                let p = meters.iter().filter_map(|x| x.GetPeakValue().ok()).fold(0f32, f32::max);
                m.set(p);
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
    Ok(())
}

fn mix_loop(stop: &AtomicBool, desk: &Mutex<Track>, mic: &Mutex<Track>, out: &dyn Fn(Packet)) -> Result<()> {
    let mut enc = Aac::new()?;
    let mut at = to_samples(now()) - LATENCY;
    while !stop.load(Relaxed) {
        std::thread::sleep(Duration::from_millis(20));
        let edge = to_samples(now()) - LATENCY;
        if edge - at > RATE * 2 {
            at = edge; // スリープ復帰など
        }
        while at + FRAME as i64 <= edge {
            let mut b = [[0f32; 2]; FRAME];
            desk.lock().unwrap().mix(at, &mut b);
            mic.lock().unwrap().mix(at, &mut b);
            let pcm: Vec<i16> = b.iter().flatten().map(|v| (soft(*v) * 32767.) as i16).collect();
            let pts = (at as i128 * TICKS as i128 / RATE as i128) as i64;
            for (t, d) in enc.encode(&pcm, pts)? {
                out(Packet { video: false, key: true, pts: t, data: d.into() });
            }
            at += FRAME as i64;
        }
    }
    Ok(())
}

/// 混ぜて音割れしないよう 0.8 以上だけ滑らかに抑える。
fn soft(v: f32) -> f32 {
    let a = v.abs();
    if a <= 0.8 {
        v
    } else {
        (0.8 + 0.2 * ((a - 0.8) / 0.2).tanh()) * v.signum()
    }
}

struct Aac(IMFTransform);
impl Aac {
    fn new() -> Result<Self> {
        unsafe {
            MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
            let m: IMFTransform = CoCreateInstance(&AACMFTEncoder, None, CLSCTX_INPROC_SERVER)?;
            let ty = |sub| -> Result<IMFMediaType> {
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                t.SetGUID(&MF_MT_SUBTYPE, sub)?;
                t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE as u32)?;
                t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                Ok(t)
            };
            let i = ty(&MFAudioFormat_PCM)?;
            i.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
            i.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE as u32 * 4)?;
            m.SetInputType(0, &i, 0)?;
            let o = ty(&MFAudioFormat_AAC)?;
            o.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24_000)?;
            m.SetOutputType(0, &o, 0)?;
            m.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            Ok(Self(m))
        }
    }
    fn encode(&mut self, pcm: &[i16], pts: Ticks) -> Result<Vec<(Ticks, Vec<u8>)>> {
        unsafe {
            let bytes = std::slice::from_raw_parts(pcm.as_ptr() as *const u8, pcm.len() * 2);
            let b = MFCreateMemoryBuffer(bytes.len() as u32)?;
            let mut p = std::ptr::null_mut();
            b.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            b.Unlock()?;
            b.SetCurrentLength(bytes.len() as u32)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&b)?;
            s.SetSampleTime(pts)?;
            s.SetSampleDuration(FRAME as i64 * TICKS / RATE)?;
            self.0.ProcessInput(0, &s, 0)?;
            let mut out = vec![];
            loop {
                let info = self.0.GetOutputStreamInfo(0)?;
                let os = MFCreateSample()?;
                os.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(4096))?)?;
                let mut d = [MFT_OUTPUT_DATA_BUFFER { pSample: std::mem::ManuallyDrop::new(Some(os.clone())), ..Default::default() }];
                let mut st = 0;
                let r = self.0.ProcessOutput(0, &mut d, &mut st);
                std::mem::ManuallyDrop::drop(&mut d[0].pSample);
                std::mem::ManuallyDrop::drop(&mut d[0].pEvents);
                match r {
                    Ok(()) => {
                        let b = os.ConvertToContiguousBuffer()?;
                        let (mut p, mut n) = (std::ptr::null_mut(), 0);
                        b.Lock(&mut p, None, Some(&mut n))?;
                        let v = std::slice::from_raw_parts(p, n as usize).to_vec();
                        b.Unlock()?;
                        if !v.is_empty() {
                            out.push((os.GetSampleTime()?, v));
                        }
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(out),
                    Err(e) => return Err(anyhow!(e)),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn track_keeps_position_and_fills_gaps() {
        let mut t = Track::default();
        t.write(1000, &[[1.; 2]; 480]);
        t.write(1485, &[[1.; 2]; 480]); // 5 サンプルの揺れ → 連続
        assert_eq!(t.q.len(), 960);
        t.write(1960 + 2000, &[[1.; 2]; 480]); // 欠落 → 無音で埋める
        assert_eq!(t.q.len(), 960 + 2000 + 480);
        let mut b = [[0.; 2]; FRAME];
        t.mix(900, &mut b);
        assert_eq!((b[99][0], b[100][0], b[1023][0]), (0., 1., 1.));
        let mut b = [[0.; 2]; FRAME];
        t.mix(1960 - 24, &mut b);
        assert_eq!((b[23][0], b[24][0]), (1., 0.));
    }
}
