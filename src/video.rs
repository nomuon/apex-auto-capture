//! ウィンドウの映像を GPU だけで縮小・色変換し、ハードウェアエンコーダーに渡す。
//!
//! 使うのは Windows 公式の Windows.Graphics.Capture のみ。ゲームのプロセスは開かない。
use crate::config::{tr, Quality};
use crate::mp4::{nals, to_avcc, Packet, Ticks, VideoFormat, TICKS};
use anyhow::{anyhow, bail, Context, Result};
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::core::{Interface, GUID};
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HMODULE, HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, DXGI_ERROR_WAS_STILL_DRAWING};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

pub enum Out {
    Format(VideoFormat),
    Packet(Packet),
    /// 録画が続けられなくなった
    Lost(String),
}

/// 映像の受け取り手。
pub type Sink = Arc<dyn Fn(Out) + Send + Sync>;

/// 検出器に渡す 1 フレーム分の GPU コピー。
#[derive(Clone)]
pub struct Snapshot {
    pub tex: ID3D11Texture2D,
    pub w: u32,
    pub h: u32,
    pub t: Ticks,
}
// SAFETY: デバイスはマルチスレッド保護を有効にして作成している。
unsafe impl Send for Snapshot {}

#[derive(Clone)]
struct Gpu {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
}
unsafe impl Send for Gpu {}
unsafe impl Sync for Gpu {}

fn gpu(kind: D3D_DRIVER_TYPE, flags: D3D11_CREATE_DEVICE_FLAG) -> Result<Gpu> {
    let (mut dev, mut ctx) = (None, None);
    unsafe {
        D3D11CreateDevice(
            None,
            kind,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | flags,
            None,
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        )?;
    }
    let (dev, ctx) = (dev.unwrap(), ctx.unwrap());
    unsafe {
        let _ = dev.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
    }
    Ok(Gpu { dev, ctx })
}

/// ウィンドウ画像のうち、枠を除いたゲーム画面の範囲。
fn client_box(hwnd: HWND, tex_w: u32, tex_h: u32) -> Option<RECT> {
    unsafe {
        let mut frame = RECT::default();
        DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut frame as *mut _ as _, 16).ok()?;
        let mut c = RECT::default();
        GetClientRect(hwnd, &mut c).ok()?;
        let mut p = POINT::default();
        let _ = ClientToScreen(hwnd, &mut p);
        let l = (p.x - frame.left).clamp(0, tex_w as i32);
        let t = (p.y - frame.top).clamp(0, tex_h as i32);
        let r = (l + c.right).min(tex_w as i32);
        let b = (t + c.bottom).min(tex_h as i32);
        (r - l >= 320 && b - t >= 200).then_some(RECT { left: l, top: t, right: r, bottom: b })
    }
}

fn target(q: Quality, w: u32, h: u32) -> (u32, u32, u32) {
    let (max_h, mbps) = match q {
        Quality::Light => (720, 8),
        Quality::Standard => (1080, 16),
        Quality::High => (2160, 30),
    };
    let k = (max_h as f32 / h as f32).min(4096. / w as f32).min(1.);
    let even = |v: u32| ((v as f32 * k).round() as u32).max(2) & !1;
    (even(w), even(h), mbps * 1_000_000)
}

/// 動いている録画。drop で止まる。
pub struct Capture {
    stop: Arc<AtomicBool>,
    want: Arc<AtomicBool>,
    snap: Arc<Mutex<Option<Snapshot>>>,
    gpu: Gpu,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Capture {
    pub fn start(hwnd: isize, q: Quality, out: Sink) -> Result<Self> {
        let gpu = gpu(D3D_DRIVER_TYPE_HARDWARE, D3D11_CREATE_DEVICE_VIDEO_SUPPORT).context("D3D11")?;
        let stop = Arc::new(AtomicBool::new(false));
        let want = Arc::new(AtomicBool::new(false));
        let snap = Arc::new(Mutex::new(None));
        let (g, s, w, n) = (gpu.clone(), stop.clone(), want.clone(), snap.clone());
        let thread = std::thread::Builder::new().name("video".into()).spawn(move || {
            crate::com_init();
            // 解像度が変わるたびに作り直す
            while !s.load(Relaxed) {
                match run(&g, HWND(hwnd as _), q, &out, &s, &w, &n) {
                    Ok(()) => {}
                    Err(e) => {
                        out(Out::Lost(format!("{e:#}")));
                        break;
                    }
                }
            }
        })?;
        Ok(Self { stop, want, snap, gpu, thread: Some(thread) })
    }
    /// 次のフレームのコピーを予約し、前回予約した分を受け取る。
    pub fn snapshot(&self) -> Option<Snapshot> {
        let s = self.snap.lock().unwrap().take();
        self.want.store(true, Relaxed);
        s
    }
    pub fn screen(&self, s: Snapshot) -> GpuScreen {
        GpuScreen { gpu: self.gpu.clone(), s, gray: vec![] }
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Session {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

fn run(g: &Gpu, hwnd: HWND, q: Quality, out: &Sink, stop: &AtomicBool, want: &AtomicBool, snap: &Mutex<Option<Snapshot>>) -> Result<()> {
    let dxgi: IDXGIDevice = g.dev.cast()?;
    let rt: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
    let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(hwnd) }.context("CreateForWindow")?;
    let size: SizeInt32 = item.Size()?;
    if size.Width < 320 || size.Height < 200 {
        std::thread::sleep(Duration::from_millis(500)); // 最小化中など
        return Ok(());
    }
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&rt, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size)?;
    let session = pool.CreateCaptureSession(&item)?;
    let _ = session.SetIsCursorCaptureEnabled(false);
    let _ = session.SetIsBorderRequired(false);
    let _ = session.SetMinUpdateInterval(TimeSpan { Duration: TICKS / 125 });
    let (tx, rx) = sync_channel::<()>(1);
    pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
        let _ = tx.try_send(());
        Ok(())
    }))?;
    session.StartCapture()?;
    let s = Session { pool, session };

    let mut enc: Option<(Converter, Encoder, RECT)> = None;
    let (mut slot, mut last): (i64, Ticks) = (0, 0);
    let mut check: Ticks = 0;
    while !stop.load(Relaxed) {
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(()) => {}
            Err(RecvTimeoutError::Timeout) => {
                unsafe { g.dev.GetDeviceRemovedReason() }.context(tr("GPU がリセットされました", "The GPU was reset"))?;
                continue;
            }
            Err(_) => bail!("capture closed"),
        }
        let Ok(mut f) = s.pool.TryGetNextFrame() else { continue };
        // 溜まっていたら最新だけ使う
        while let Ok(n) = s.pool.TryGetNextFrame() {
            let _ = f.Close();
            f = n;
        }
        let c = f.ContentSize()?;
        if (c.Width, c.Height) != (size.Width, size.Height) {
            return Ok(());
        }
        let t = f.SystemRelativeTime()?.Duration;
        // 60fps の格子に揃えて間引く (滑らかに再生でき、編集ソフトでも扱いやすい)
        let mut n = (t * 60 + TICKS / 2) / TICKS;
        if n == slot && t - last > TICKS / 100 {
            n += 1; // 60fps 前後のゲームで境目をまたいだだけ
        }
        if n <= slot {
            let _ = f.Close();
            continue;
        }
        (slot, last) = (n, t);

        let tex: ID3D11Texture2D = unsafe { f.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()? };
        if t >= check {
            check = t + TICKS;
            let Some(b) = client_box(hwnd, size.Width as u32, size.Height as u32) else { continue };
            if enc.as_ref().map_or(true, |e| e.2 != b) {
                if enc.is_some() {
                    return Ok(()); // 枠の有無が変わった
                }
                let (w, h) = ((b.right - b.left) as u32, (b.bottom - b.top) as u32);
                let (ow, oh, rate) = target(q, w, h);
                let conv = Converter::new(g, (size.Width as u32, size.Height as u32), b, ow, oh)?;
                enc = Some((conv, Encoder::new(g, ow, oh, rate, out.clone())?, b));
            }
        }
        let Some((conv, en, b)) = &mut enc else { continue };
        if want.swap(false, Relaxed) {
            *snap.lock().unwrap() = Some(copy_region(g, &tex, b, t)?);
        }
        // GPU が詰まっていたら、変換もせずにコマを落とす (ゲーム優先)
        if !en.ready()? {
            let _ = f.Close();
            continue;
        }
        let nv12 = conv.convert(&tex)?;
        let _ = f.Close();
        en.push(nv12, slot * TICKS / 60)?;
    }
    Ok(())
}

fn tex_desc(w: u32, h: u32, f: DXGI_FORMAT) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: f,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        ..Default::default()
    }
}
fn texture(g: &Gpu, d: &D3D11_TEXTURE2D_DESC) -> Result<ID3D11Texture2D> {
    let mut t = None;
    unsafe { g.dev.CreateTexture2D(d, None, Some(&mut t))? };
    Ok(t.unwrap())
}

fn copy_region(g: &Gpu, src: &ID3D11Texture2D, b: &RECT, t: Ticks) -> Result<Snapshot> {
    let (w, h) = ((b.right - b.left) as u32, (b.bottom - b.top) as u32);
    let tex = texture(g, &tex_desc(w, h, DXGI_FORMAT_B8G8R8A8_UNORM))?;
    let r = D3D11_BOX { left: b.left as u32, top: b.top as u32, front: 0, right: b.right as u32, bottom: b.bottom as u32, back: 1 };
    unsafe { g.ctx.CopySubresourceRegion(&tex, 0, 0, 0, 0, src, 0, Some(&r)) };
    Ok(Snapshot { tex, w, h, t })
}

/// 検出器に渡す 1 フレーム。GPU を待つのが 1 回で済むよう、最初に全体を白黒にして持つ。
pub struct GpuScreen {
    gpu: Gpu,
    s: Snapshot,
    gray: Vec<u8>,
}
impl GpuScreen {
    fn load(&self) -> Result<Vec<u8>> {
        let (w, h) = (self.s.w, self.s.h);
        let mut d = tex_desc(w, h, DXGI_FORMAT_B8G8R8A8_UNORM);
        d.Usage = D3D11_USAGE_STAGING;
        d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let st = texture(&self.gpu, &d)?;
        let ctx = &self.gpu.ctx;
        unsafe {
            ctx.CopyResource(&st, &self.s.tex);
            ctx.Flush();
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            // 録画スレッドを待たせないよう、GPU の完了はロックを持たずに待つ
            let until = std::time::Instant::now() + Duration::from_millis(1500);
            loop {
                match ctx.Map(&st, 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32, Some(&mut m)) {
                    Ok(()) => break,
                    Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING && std::time::Instant::now() < until => {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Err(e) => return Err(e.into()),
                }
            }
            let mut v = Vec::with_capacity((w * h) as usize);
            for r in 0..h as usize {
                let p = std::slice::from_raw_parts((m.pData as *const u8).add(r * m.RowPitch as usize), w as usize * 4);
                v.extend(p.chunks_exact(4).map(|c| ((c[0] as u32 * 29 + c[1] as u32 * 150 + c[2] as u32 * 77) >> 8) as u8));
            }
            ctx.Unmap(&st, 0);
            Ok(v)
        }
    }
}
impl crate::detect::Screen for GpuScreen {
    fn size(&self) -> (u32, u32) {
        (self.s.w, self.s.h)
    }
    fn gray(&mut self, x: u32, y: u32, w: u32, h: u32) -> Result<Vec<u8>> {
        if self.gray.is_empty() {
            self.gray = self.load()?;
        }
        let n = self.s.w as usize;
        Ok((y..y + h).flat_map(|r| &self.gray[r as usize * n + x as usize..][..w as usize]).copied().collect())
    }
}

/// BGRA → 縮小 + NV12 (BT.709 limited)。GPU の動画回路で行う。
struct Converter {
    vdev: ID3D11VideoDevice,
    vctx: ID3D11VideoContext1,
    en: ID3D11VideoProcessorEnumerator,
    vp: ID3D11VideoProcessor,
    outs: Vec<(ID3D11Texture2D, ID3D11VideoProcessorOutputView)>,
    next: usize,
    input: (ID3D11Texture2D, ID3D11VideoProcessorInputView),
    ctx: ID3D11DeviceContext,
}
const POOL: usize = 8;

impl Converter {
    fn new(g: &Gpu, src: (u32, u32), b: RECT, ow: u32, oh: u32) -> Result<Self> {
        let vdev: ID3D11VideoDevice = g.dev.cast()?;
        let vctx: ID3D11VideoContext1 = g.ctx.cast()?;
        let fps = DXGI_RATIONAL { Numerator: 60, Denominator: 1 };
        let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: fps,
            InputWidth: src.0,
            InputHeight: src.1,
            OutputFrameRate: fps,
            OutputWidth: ow,
            OutputHeight: oh,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        unsafe {
            let en = vdev.CreateVideoProcessorEnumerator(&desc)?;
            let vp = vdev.CreateVideoProcessor(&en, 0)?;
            vctx.VideoProcessorSetStreamSourceRect(&vp, 0, true, Some(&b));
            vctx.VideoProcessorSetStreamFrameFormat(&vp, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
            vctx.VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
            vctx.VideoProcessorSetStreamColorSpace1(&vp, 0, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
            vctx.VideoProcessorSetOutputColorSpace1(&vp, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
            let mut outs = vec![];
            for _ in 0..POOL {
                let mut d = tex_desc(ow, oh, DXGI_FORMAT_NV12);
                d.BindFlags = (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_VIDEO_ENCODER.0) as u32;
                let t = texture(g, &d)?;
                let vd = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 } },
                };
                let mut v = None;
                vdev.CreateVideoProcessorOutputView(&t, &en, &vd, Some(&mut v))?;
                outs.push((t, v.unwrap()));
            }
            let mut d = tex_desc(src.0, src.1, DXGI_FORMAT_B8G8R8A8_UNORM);
            d.BindFlags = D3D11_BIND_RENDER_TARGET.0 as u32;
            let t = texture(g, &d)?;
            let iv = input_view(&vdev, &en, &t)?;
            Ok(Self { vdev, vctx, en, vp, outs, next: 0, input: (t, iv), ctx: g.ctx.clone() })
        }
    }
    fn convert(&mut self, src: &ID3D11Texture2D) -> Result<&ID3D11Texture2D> {
        self.next = (self.next + 1) % POOL;
        unsafe {
            // 多くの GPU ではキャプチャ画像を直接読める。だめなら 1 回コピーする
            let direct = input_view(&self.vdev, &self.en, src).ok();
            if direct.is_none() {
                self.ctx.CopyResource(&self.input.0, src);
            }
            let v = direct.unwrap_or_else(|| self.input.1.clone());
            let mut st = D3D11_VIDEO_PROCESSOR_STREAM { Enable: true.into(), pInputSurface: ManuallyDrop::new(Some(v)), ..Default::default() };
            let r = self.vctx.VideoProcessorBlt(&self.vp, &self.outs[self.next].1, 0, std::slice::from_ref(&st));
            ManuallyDrop::drop(&mut st.pInputSurface);
            r?;
        }
        Ok(&self.outs[self.next].0)
    }
}
fn input_view(d: &ID3D11VideoDevice, en: &ID3D11VideoProcessorEnumerator, t: &ID3D11Texture2D) -> Result<ID3D11VideoProcessorInputView> {
    let vd = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
        FourCC: 0,
        ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: 0 } },
    };
    let mut v = None;
    unsafe { d.CreateVideoProcessorInputView(t, en, &vd, Some(&mut v))? };
    v.ok_or_else(|| anyhow!("input view"))
}

/// ハードウェア H.264 エンコーダー (NVENC / AMF / Quick Sync) を専用スレッドで動かす。
struct Encoder {
    tx: Option<SyncSender<IMFSampleSend>>,
    stop: Arc<AtomicBool>,
    /// エンコーダーに渡して、まだ出てきていないコマ数
    inflight: Arc<AtomicUsize>,
    /// 最後に渡せた時刻
    alive: std::time::Instant,
    thread: Option<std::thread::JoinHandle<()>>,
}
struct IMFSampleSend(IMFSample);
unsafe impl Send for IMFSampleSend {}
struct MftSend(IMFTransform, IMFActivate);
unsafe impl Send for MftSend {}

fn pack(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}

impl Encoder {
    fn new(g: &Gpu, w: u32, h: u32, rate: u32, out: Sink) -> Result<Self> {
        unsafe {
            MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
            let info = |sub| MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: sub };
            let (mut list, mut n) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0u32);
            MFTEnumEx(
                MFT_CATEGORY_VIDEO_ENCODER,
                MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
                Some(&info(MFVideoFormat_NV12)),
                Some(&info(MFVideoFormat_H264)),
                &mut list,
                &mut n,
            )?;
            let acts: Vec<IMFActivate> = (0..n as usize).filter_map(|i| (*list.add(i)).take()).collect();
            CoTaskMemFree(Some(list as _));
            let mut mgr = None;
            let mut token = 0;
            MFCreateDXGIDeviceManager(&mut token, &mut mgr)?;
            let mgr = mgr.unwrap();
            mgr.ResetDevice(&g.dev, token)?;
            // 複数 GPU の環境では、このデバイスで動くものが見つかるまで試す
            let mut last = anyhow!(tr("ハードウェアエンコーダーがありません", "No hardware encoder found"));
            for a in acts {
                match Self::setup(&a, &mgr, w, h, rate) {
                    Ok(m) => return Self::spawn(MftSend(m, a), w, h, out),
                    Err(e) => {
                        let _ = a.ShutdownObject();
                        last = e.context(tr("ハードウェアエンコーダーを初期化できません", "Could not start the hardware encoder"));
                    }
                }
            }
            Err(last)
        }
    }

    unsafe fn setup(a: &IMFActivate, mgr: &IMFDXGIDeviceManager, w: u32, h: u32, rate: u32) -> Result<IMFTransform> {
        let m: IMFTransform = a.ActivateObject()?;
        m.GetAttributes()?.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
        m.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, mgr.as_raw() as usize)?;
        let ty = |sub: &GUID| -> Result<IMFMediaType> {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, sub)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, pack(w, h))?;
            t.SetUINT64(&MF_MT_FRAME_RATE, pack(60, 1))?;
            t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
            t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
            t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
            t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
            Ok(t)
        };
        let ot = ty(&MFVideoFormat_H264)?;
        ot.SetUINT32(&MF_MT_AVG_BITRATE, rate)?;
        ot.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        // 対応していない設定は無視してよい
        if let Ok(c) = m.cast::<ICodecAPI>() {
            let set = |k: &GUID, v: u32| {
                let _ = c.SetValue(k, &VARIANT::from(v));
            };
            set(&CODECAPI_AVEncCommonRateControlMode, eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32);
            set(&CODECAPI_AVEncCommonMeanBitRate, rate);
            set(&CODECAPI_AVEncCommonMaxBitRate, rate * 3 / 2);
            set(&CODECAPI_AVEncMPVGOPSize, 60);
            set(&CODECAPI_AVEncMPVDefaultBPictureCount, 0);
        }
        m.SetOutputType(0, &ot, 0)?;
        m.SetInputType(0, &ty(&MFVideoFormat_NV12)?, 0)?;
        Ok(m)
    }

    fn spawn(m: MftSend, w: u32, h: u32, out: Sink) -> Result<Self> {
        let (tx, rx) = sync_channel::<IMFSampleSend>(POOL);
        let stop = Arc::new(AtomicBool::new(false));
        let inflight = Arc::new(AtomicUsize::new(0));
        let (st, inf) = (stop.clone(), inflight.clone());
        let thread = std::thread::Builder::new().name("encoder".into()).spawn(move || {
            crate::com_init();
            let m = m;
            if let Err(e) = encode_loop(&m.0, rx, w, h, &out, &st, &inf) {
                out(Out::Lost(format!("encoder: {e:#}")));
            }
            unsafe {
                let _ = m.0.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
                let _ = m.1.ShutdownObject();
            }
        })?;
        Ok(Self { tx: Some(tx), stop, inflight, alive: std::time::Instant::now(), thread: Some(thread) })
    }

    /// 次のコマを受け取れるか。テクスチャを使い回すので、余裕を 2 枚残す。
    fn ready(&mut self) -> Result<bool> {
        if self.inflight.load(Relaxed) < POOL - 2 {
            self.alive = std::time::Instant::now();
            return Ok(true);
        }
        if self.alive.elapsed() > Duration::from_secs(3) {
            bail!(tr("エンコーダーが応答しません", "The encoder stopped responding"));
        }
        Ok(false)
    }

    fn push(&self, t: &ID3D11Texture2D, pts: Ticks) -> Result<()> {
        unsafe {
            let buf = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, t, 0, false)?;
            let len = buf.cast::<IMF2DBuffer>()?.GetContiguousLength()?;
            buf.SetCurrentLength(len)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&buf)?;
            s.SetSampleTime(pts)?;
            s.SetSampleDuration(TICKS / 60)?;
            match self.tx.as_ref().unwrap().try_send(IMFSampleSend(s)) {
                Ok(()) => {
                    self.inflight.fetch_add(1, Relaxed);
                    Ok(())
                }
                Err(TrySendError::Full(_)) => Ok(()),
                Err(_) => bail!("encoder stopped"),
            }
        }
    }
}
impl Drop for Encoder {
    fn drop(&mut self) {
        self.tx = None;
        self.stop.store(true, Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn encode_loop(m: &IMFTransform, rx: Receiver<IMFSampleSend>, w: u32, h: u32, out: &Sink, stop: &AtomicBool, inflight: &AtomicUsize) -> Result<()> {
    unsafe {
        let ev: IMFMediaEventGenerator = m.cast()?;
        m.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
        m.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        let mut sent = false;
        let mut need = 0u32;
        while !stop.load(Relaxed) {
            // 入力待ちの間も出力を遅らせない
            let e = match ev.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                Ok(e) => Some(e),
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => None,
                Err(e) => return Err(e.into()),
            };
            match e.map(|e| e.GetType()).transpose()? {
                Some(t) if t == METransformNeedInput.0 as u32 => need += 1,
                Some(t) if t == METransformHaveOutput.0 as u32 => {
                    let mut b = [MFT_OUTPUT_DATA_BUFFER::default()];
                    let mut st = 0;
                    let r = m.ProcessOutput(0, &mut b, &mut st);
                    let s = ManuallyDrop::take(&mut b[0].pSample);
                    drop(ManuallyDrop::take(&mut b[0].pEvents));
                    match r {
                        Ok(()) => {}
                        Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                            let t = m.GetOutputAvailableType(0, 0)?;
                            m.SetOutputType(0, &t, 0)?;
                            continue;
                        }
                        Err(e) => return Err(e.into()),
                    }
                    let Some(s) = s else { continue };
                    let _ = inflight.try_update(Relaxed, Relaxed, |n| n.checked_sub(1));
                    emit(m, &s, w, h, &mut sent, out)?;
                }
                Some(t) if t == MEError.0 as u32 => bail!(tr("エンコーダーのエラー", "Encoder error")),
                Some(_) => {}
                None if need > 0 => match rx.recv_timeout(Duration::from_millis(4)) {
                    Ok(s) => {
                        m.ProcessInput(0, &s.0, 0)?;
                        need -= 1;
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return Ok(()),
                },
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        Ok(())
    }
}

unsafe fn emit(m: &IMFTransform, s: &IMFSample, w: u32, h: u32, sent: &mut bool, out: &Sink) -> Result<()> {
    let key = s.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0;
    let pts = s.GetSampleTime()?;
    let buf = s.ConvertToContiguousBuffer()?;
    let (mut p, mut n) = (std::ptr::null_mut(), 0);
    buf.Lock(&mut p, None, Some(&mut n))?;
    let raw = std::slice::from_raw_parts(p, n as usize).to_vec();
    buf.Unlock()?;
    if !*sent {
        let find = |b: &[u8]| {
            let v = nals(b);
            let g = |k| v.iter().find(|n| n[0] & 31 == k).map(|n| n.to_vec());
            g(7).zip(g(8))
        };
        let mut fmt = find(&raw);
        if fmt.is_none() {
            let (mut p, mut n) = (std::ptr::null_mut::<u8>(), 0);
            m.GetOutputCurrentType(0)?.GetAllocatedBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut p, &mut n)?;
            fmt = find(std::slice::from_raw_parts(p, n as usize));
            CoTaskMemFree(Some(p as _));
        }
        let (sps, pps) = fmt.ok_or_else(|| anyhow!("no SPS/PPS"))?;
        if sps.len() < 4 {
            bail!("bad SPS");
        }
        out(Out::Format(VideoFormat { width: w, height: h, sps, pps }));
        *sent = true;
    }
    out(Out::Packet(Packet { video: true, key, pts, data: to_avcc(&raw).into() }));
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frame_reaches_the_detector_unchanged() {
        use crate::detect::Screen;
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
        // GPU のない環境でも動くソフトウェア描画で確かめる
        let g = gpu(D3D_DRIVER_TYPE_WARP, Default::default()).unwrap();
        let (w, h) = (1922u32, 1201u32); // 行の幅が揃わない大きさ
        let px: Vec<u8> = (0..w * h).flat_map(|i| [(i % 251) as u8, (i / w % 253) as u8, 0, 255]).collect();
        let init = D3D11_SUBRESOURCE_DATA { pSysMem: px.as_ptr() as _, SysMemPitch: w * 4, SysMemSlicePitch: 0 };
        let mut t = None;
        unsafe { g.dev.CreateTexture2D(&tex_desc(w, h, DXGI_FORMAT_B8G8R8A8_UNORM), Some(&init), Some(&mut t)).unwrap() };
        let s = copy_region(&g, &t.unwrap(), &RECT { left: 1, top: 1, right: 1921, bottom: 1201 }, 0).unwrap();
        let mut s = GpuScreen { gpu: g, s, gray: vec![] };
        assert_eq!(s.size(), (1920, 1200));
        let v = s.gray(700, 900, 30, 20).unwrap();
        for (i, v) in v.iter().enumerate() {
            let n = (901 + i as u32 / 30) * w + 701 + i as u32 % 30;
            assert_eq!(*v as u32, (n % 251 * 29 + n / w % 253 * 150) >> 8);
        }
    }
    #[test]
    fn output_sizes() {
        assert_eq!(target(Quality::Standard, 1920, 1200), (1728, 1080, 16_000_000));
        assert_eq!(target(Quality::Light, 1920, 1080), (1280, 720, 8_000_000));
        assert_eq!(target(Quality::High, 5120, 1440), (4096, 1152, 30_000_000));
        assert_eq!(target(Quality::Standard, 1280, 720), (1280, 720, 16_000_000));
    }
}
