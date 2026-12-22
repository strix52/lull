//! WinRT MediaPlayer in frame-server mode, presented through DirectComposition.
//!
//! The swap chain is created on the first frame, once the natural video size is
//! known. It keeps the video aspect, is never larger than the cover size, and a
//! DirectComposition scale and offset fill the display and crop the overflow.
//! Nothing is committed to the window until a frame has been presented, so the
//! stock wallpaper stays visible while a clip opens or if it never decodes.
//!
//! The decoder can be released while the swap chain keeps the last frame on
//! screen. A new decoder later presents into the same swap chain.

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Foundation::{TimeSpan, TypedEventHandler, Uri};
use windows::Graphics::DirectX::Direct3D11::IDirect3DSurface;
use windows::Media::Core::MediaSource;
use windows::Media::Playback::{MediaPlaybackSession, MediaPlayer, MediaPlayerFailedEventArgs};
use windows::Win32::Foundation::{E_INVALIDARG, E_UNEXPECTED, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, ID3D11Device, ID3D11Texture2D,
};
use windows::Win32::Graphics::DirectComposition::{
    DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR, DCompositionCreateDevice, IDCompositionDevice,
    IDCompositionTarget, IDCompositionTransform, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_PRESENT,
    DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIAdapter, IDXGIDevice, IDXGIDevice3, IDXGIFactory2,
    IDXGISurface, IDXGISwapChain1,
};
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11SurfaceFromDXGISurface;
use windows::Win32::UI::Shell::UrlCreateFromPathW;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{HSTRING, IInspectable, Interface, PCWSTR, PWSTR, Result};

use crate::log::log;
use crate::still::Frame;

/// The live wallpaper on one desktop host window. It has two parts:
///
/// - the display (`FrameSink`): D3D device, DirectComposition tree and the swap
///   chain that holds the last presented frame. It lives as long as the player.
/// - the decoder (`Decoder`): the `MediaPlayer` and its handlers. `release`
///   drops it to free the decode memory, and `reopen` builds a new one that
///   presents into the same swap chain, so the last frame stays on screen.
///
/// Drop clears the window, so the stock wallpaper shows again.
pub struct Player {
    decoder: Option<Decoder>,
    sink: Arc<Mutex<FrameSink>>,
    path: PathBuf,
    /// Where the next decoder starts. Saved by `release`.
    resume_at: Option<TimeSpan>,
    notify: usize,
}

/// Posts `message` with `generation` to the control window.
fn notify(hwnd: usize, message: u32, generation: usize) {
    let _ = unsafe {
        PostMessageW(
            Some(HWND(hwnd as _)),
            message,
            WPARAM(generation),
            LPARAM(0),
        )
    };
}

impl Player {
    /// Starts at `start`, or at the beginning. A failure after `open` returns
    /// posts `WM_APP_MEDIA_FAILED` (or `WM_APP_DEVICE_LOST`) with `generation`
    /// to `notify`.
    pub fn open(
        hwnd: HWND,
        width: u32,
        height: u32,
        path: &Path,
        start: Option<TimeSpan>,
        notify_hwnd: HWND,
        generation: usize,
    ) -> Result<Self> {
        let notify = notify_hwnd.0 as usize;
        let sink = Arc::new(Mutex::new(FrameSink::new(hwnd, width, height, notify)?));
        let mut player = Self {
            decoder: None,
            sink,
            path: path.to_owned(),
            resume_at: start,
            notify,
        };
        player.reopen(generation)?;
        Ok(player)
    }

    /// True after `release` or `replace`, until `reopen`.
    pub fn is_released(&self) -> bool {
        self.decoder.is_none()
    }

    pub fn set_paused(&self, paused: bool) -> Result<()> {
        match &self.decoder {
            Some(decoder) => decoder.set_paused(paused),
            None if paused => Ok(()),
            None => Err(E_UNEXPECTED.into()),
        }
    }

    /// Closes the decoder and keeps the last frame on screen. Returns the
    /// saved position, where `reopen` starts again.
    pub fn release(&mut self) -> Option<Duration> {
        let decoder = self.decoder.take()?;
        self.resume_at = decoder.position();
        drop(decoder);
        self.resume_at.map(from_time_span)
    }

    /// Where a player that replaces this one should start.
    pub fn position(&self) -> Option<TimeSpan> {
        match &self.decoder {
            Some(decoder) => decoder.position(),
            None => self.resume_at,
        }
    }

    /// Copies the current frame. Fails while no decoder shows one.
    pub fn capture(&self) -> Result<Frame> {
        let decoder = self.decoder.as_ref().ok_or(E_UNEXPECTED)?;
        let sink = self.sink.lock().map_err(|_| E_UNEXPECTED)?;
        sink.capture(&decoder.media)
    }

    /// Switches to another file. The current frame stays on screen until the
    /// new decoder, built by `reopen`, presents its first frame.
    pub fn replace(&mut self, path: &Path) {
        self.decoder = None;
        self.path = path.to_owned();
        self.resume_at = None;
    }

    /// Builds a new decoder that plays from the saved position into the
    /// existing swap chain. Does nothing while a decoder runs.
    pub fn reopen(&mut self, generation: usize) -> Result<()> {
        if self.decoder.is_some() {
            return Ok(());
        }
        let start = self.resume_at.and_then(seek_target);
        self.decoder = Some(Decoder::open(
            &self.sink,
            &self.path,
            self.notify,
            generation,
            start,
        )?);
        self.resume_at = None;
        Ok(())
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.decoder = None;
        if let Ok(sink) = self.sink.lock() {
            sink.detach();
        }
    }
}

/// Saved positions closer to the start than this are not worth a seek.
const MIN_SEEK: TimeSpan = TimeSpan {
    Duration: 1_000_000,
};
/// Presenting resumes this long after the first held frame, even if no seek
/// completes. Held frames are offered again quickly, so count time, not frames.
const MAX_HOLD: Duration = Duration::from_secs(2);

/// The position a new decoder seeks to before it shows a frame, if any.
fn seek_target(saved: TimeSpan) -> Option<TimeSpan> {
    (saved.Duration >= MIN_SEEK.Duration).then_some(saved)
}

fn from_time_span(span: TimeSpan) -> Duration {
    Duration::from_nanos(
        u64::try_from(span.Duration)
            .unwrap_or(0)
            .saturating_mul(100),
    )
}

/// One `MediaPlayer` in frame-server mode, with its handlers.
struct Decoder {
    media: MediaPlayer,
    session: MediaPlaybackSession,
    frame_token: i64,
    failed_token: i64,
    opened_token: i64,
    seek_token: i64,
    enabled: Arc<AtomicBool>,
    start: Option<TimeSpan>,
    /// True until the seek to `start` completes.
    held: Arc<AtomicBool>,
    sink: Arc<Mutex<FrameSink>>,
}

impl Decoder {
    /// With `start`, frames are held back until the seek to `start` completes,
    /// so the screen goes straight from the last frame to the resumed one.
    fn open(
        sink: &Arc<Mutex<FrameSink>>,
        path: &Path,
        target: usize,
        generation: usize,
        start: Option<TimeSpan>,
    ) -> Result<Self> {
        let source = MediaSource::CreateFromUri(&file_uri(path)?)?;
        if let Ok(mut sink) = sink.lock() {
            sink.attach(generation);
        }
        let media = MediaPlayer::new()?;
        let session = media.PlaybackSession()?;
        let held = Arc::new(AtomicBool::new(start.is_some()));
        // From here on, Drop removes the handlers and closes the player if a
        // later step fails.
        let mut decoder = Self {
            media,
            session,
            frame_token: 0,
            failed_token: 0,
            opened_token: 0,
            seek_token: 0,
            enabled: Arc::new(AtomicBool::new(true)),
            start,
            held: Arc::clone(&held),
            sink: Arc::clone(sink),
        };
        let media = &decoder.media;
        media.CommandManager()?.SetIsEnabled(false)?;
        media.SetIsMuted(true)?;
        media.SetIsLoopingEnabled(true)?;
        media.SetIsVideoFrameServerEnabled(true)?;
        media.SetRealTimePlayback(true)?;
        decoder.failed_token = media.MediaFailed(&TypedEventHandler::<
            MediaPlayer,
            MediaPlayerFailedEventArgs,
        >::new(move |_, args| {
            if let Some(args) = args.as_ref() {
                log!("Frame server media failed: {:?}", args.ErrorMessage());
            }
            notify(target, crate::WM_APP_MEDIA_FAILED, generation);
            Ok(())
        }))?;
        if start.is_some() {
            decoder.seek_token = decoder.session.SeekCompleted(&TypedEventHandler::<
                MediaPlaybackSession,
                IInspectable,
            >::new({
                let held = Arc::clone(&held);
                move |session, _| {
                    if held.swap(false, Ordering::AcqRel) {
                        let at = session
                            .as_ref()
                            .and_then(|session| session.Position().ok())
                            .map(from_time_span)
                            .unwrap_or_default();
                        log!("Frame server resumed at {:.2} s", at.as_secs_f64());
                    }
                    Ok(())
                }
            }))?;
        }
        decoder.opened_token =
            media.MediaOpened(&TypedEventHandler::<MediaPlayer, IInspectable>::new({
                let held = Arc::clone(&held);
                let enabled = Arc::clone(&decoder.enabled);
                move |sender, _| {
                    let session = sender
                        .as_ref()
                        .and_then(|media| media.PlaybackSession().ok());
                    let size = session.as_ref().and_then(|session| {
                        Some((
                            session.NaturalVideoWidth().ok()?,
                            session.NaturalVideoHeight().ok()?,
                        ))
                    });
                    if !matches!(size, Some((w, h)) if w > 0 && h > 0) {
                        log!("Frame server: the file has no video track");
                        notify(target, crate::WM_APP_MEDIA_FAILED, generation);
                    } else if let Some(start) = start {
                        let seek = session.map_or(Err(E_UNEXPECTED.into()), |session| {
                            session.SetPosition(start)
                        });
                        if let Err(error) = seek {
                            log!("Frame server seek failed: {error}");
                            held.store(false, Ordering::Release);
                        }
                        // Play once the seek is set, so no frame from the
                        // start of the file is decoded first.
                        if let Some(media) = sender.as_ref()
                            && enabled.load(Ordering::Acquire)
                            && let Err(error) = media.Play()
                        {
                            log!("Frame server play after seek failed: {error}");
                        }
                    }
                    Ok(())
                }
            }))?;
        decoder.frame_token =
            media.VideoFrameAvailable(&TypedEventHandler::<MediaPlayer, IInspectable>::new({
                let sink = Arc::clone(sink);
                let enabled = Arc::clone(&decoder.enabled);
                let first_held = Mutex::new(None::<Instant>);
                move |sender, _| {
                    if held.load(Ordering::Acquire) {
                        let waited = first_held
                            .lock()
                            .map(|mut first| first.get_or_insert_with(Instant::now).elapsed())
                            .unwrap_or(MAX_HOLD);
                        if waited < MAX_HOLD {
                            return Ok(());
                        }
                        held.store(false, Ordering::Release);
                        log!("Frame server: no seek completed; presenting anyway");
                    }
                    if let (Some(media), Ok(mut sink)) = (sender.as_ref(), sink.lock())
                        && enabled.load(Ordering::Acquire)
                    {
                        sink.present(media);
                    }
                    Ok(())
                }
            }))?;
        media.SetSource(&source)?;
        // With `start`, MediaOpened seeks first and then plays.
        if start.is_none() {
            media.Play()?;
        }
        Ok(decoder)
    }

    /// Before the seek completes, the session still reports the file start.
    fn position(&self) -> Option<TimeSpan> {
        if self.held.load(Ordering::Acquire) {
            self.start
        } else {
            self.session.Position().ok()
        }
    }

    fn set_paused(&self, paused: bool) -> Result<()> {
        self.enabled.store(!paused, Ordering::Release);
        if paused {
            self.media.Pause()
        } else {
            self.media.Play()
        }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        self.enabled.store(false, Ordering::Release);
        // A zero token means that handler was never registered.
        if self.frame_token != 0 {
            let _ = self.media.RemoveVideoFrameAvailable(self.frame_token);
        }
        if self.failed_token != 0 {
            let _ = self.media.RemoveMediaFailed(self.failed_token);
        }
        if self.opened_token != 0 {
            let _ = self.media.RemoveMediaOpened(self.opened_token);
        }
        if self.seek_token != 0 {
            let _ = self.session.RemoveSeekCompleted(self.seek_token);
        }
        let _ = self.media.Close();
        // Waits for any callback still presenting. The swap chain keeps the
        // last frame. Trim frees driver memory the decoder left behind.
        if let Ok(sink) = self.sink.lock() {
            sink.trim();
        }
    }
}

/// How a video maps onto the display: buffer size, uniform scale, and offset.
#[derive(Debug, PartialEq)]
pub struct Fit {
    pub buffer: (u32, u32),
    pub scale: f32,
    pub offset: (f32, f32),
}

/// Cover-fit: fill the display, keep the aspect ratio, center and crop the rest.
/// The buffer is the video size, or the cover size when the video is larger.
pub fn cover_fit(display: (u32, u32), video: (u32, u32)) -> Fit {
    let (dw, dh) = (f64::from(display.0), f64::from(display.1));
    if video.0 == 0 || video.1 == 0 {
        return Fit {
            buffer: display,
            scale: 1.0,
            offset: (0.0, 0.0),
        };
    }
    let (vw, vh) = (f64::from(video.0), f64::from(video.1));
    let shrink = (dw / vw).max(dh / vh).min(1.0);
    let (bw, bh) = (
        ((vw * shrink).round() as u32).max(1),
        ((vh * shrink).round() as u32).max(1),
    );
    let scale = (dw / f64::from(bw)).max(dh / f64::from(bh));
    Fit {
        buffer: (bw, bh),
        scale: scale as f32,
        offset: (
            ((dw - f64::from(bw) * scale) / 2.0) as f32,
            ((dh - f64::from(bh) * scale) / 2.0) as f32,
        ),
    }
}

struct Video {
    swap_chain: IDXGISwapChain1,
    surface: IDirect3DSurface,
    /// The natural video size this swap chain was built for.
    natural: (u32, u32),
    shown: bool,
}

/// True when a decoder of size `natural` needs a new swap chain.
fn needs_rebuild(current: Option<(u32, u32)>, natural: (u32, u32)) -> bool {
    current != Some(natural)
}

struct FrameSink {
    d3d: ID3D11Device,
    factory: IDXGIFactory2,
    device: IDCompositionDevice,
    target: IDCompositionTarget,
    visual: IDCompositionVisual,
    display: (u32, u32),
    video: Option<Video>,
    /// Set when a new decoder attaches: its first frame checks the video size.
    check_size: bool,
    broken: bool,
    reported_error: bool,
    notify: usize,
    generation: usize,
}

// SAFETY: the sink is only used behind its mutex, so calls never overlap. The
// D3D11 device is multithread-protected, and DXGI and DirectComposition objects
// carry no apartment affinity when callers serialize access.
unsafe impl Send for FrameSink {}

impl FrameSink {
    fn new(hwnd: HWND, width: u32, height: u32, notify: usize) -> Result<Self> {
        let d3d = crate::player::create_device()?;
        let dxgi: IDXGIDevice = d3d.cast()?;
        unsafe {
            let adapter: IDXGIAdapter = dxgi.GetAdapter()?;
            let factory: IDXGIFactory2 = adapter.GetParent()?;
            let device: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let target = device.CreateTargetForHwnd(hwnd, true)?;
            let visual = device.CreateVisual()?;
            Ok(Self {
                d3d,
                factory,
                device,
                target,
                visual,
                display: (width, height),
                video: None,
                check_size: true,
                broken: false,
                reported_error: false,
                notify,
                generation: 0,
            })
        }
    }

    /// Prepares for a new decoder. Its failures carry `generation`.
    fn attach(&mut self, generation: usize) {
        self.generation = generation;
        self.check_size = true;
        self.reported_error = false;
    }

    fn present(&mut self, media: &MediaPlayer) {
        if self.broken {
            return;
        }
        if self.check_size {
            let rebuilt = natural_size(media).and_then(|natural| {
                if needs_rebuild(self.video.as_ref().map(|video| video.natural), natural) {
                    if self.video.is_some() {
                        log!("Frame server: video size changed; new swap chain");
                    }
                    // The old swap chain stays on screen until the new one is
                    // committed after its first present.
                    self.video = Some(self.create_video(natural)?);
                } else {
                    log!("Frame server: new decoder presents into the kept swap chain");
                }
                Ok(())
            });
            if let Err(error) = rebuilt {
                log!("Frame server setup failed: {error}");
                self.lose_device();
                return;
            }
            self.check_size = false;
        }
        let Some(video) = self.video.as_mut() else {
            return;
        };
        let result = media
            .CopyFrameToVideoSurface(&video.surface)
            .and_then(|()| unsafe { video.swap_chain.Present(0, DXGI_PRESENT(0)).ok() });
        match result {
            Ok(()) if !video.shown => match unsafe { self.device.Commit() } {
                Ok(()) => {
                    video.shown = true;
                    log!("Frame server presented its first frame");
                }
                Err(error) if !self.reported_error => {
                    self.reported_error = true;
                    log!("Frame server commit failed: {error}");
                }
                Err(_) => {}
            },
            Ok(()) => {}
            Err(error) => {
                let code = error.code();
                if matches!(
                    code,
                    DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET | DXGI_ERROR_DEVICE_HUNG
                ) || unsafe { self.d3d.GetDeviceRemovedReason() }.is_err()
                {
                    log!("Frame server device lost: {error}");
                    self.lose_device();
                } else if !self.reported_error {
                    self.reported_error = true;
                    log!("Frame server present failed: {error}");
                }
            }
        }
    }

    /// Copies the frame to its own texture and reads that back. The swap chain
    /// cannot be read: its contents are undefined after a flip-discard present.
    fn capture(&self, media: &MediaPlayer) -> Result<Frame> {
        let video = self.video.as_ref().filter(|video| video.shown);
        let (width, height) = cover_fit(self.display, video.ok_or(E_UNEXPECTED)?.natural).buffer;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        };
        unsafe {
            let texture = self.texture(&desc)?;
            let surface: IDirect3DSurface =
                CreateDirect3D11SurfaceFromDXGISurface(&texture.cast::<IDXGISurface>()?)?.cast()?;
            media.CopyFrameToVideoSurface(&surface)?;
            let staging = self.texture(&D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..desc
            })?;
            let context = self.d3d.GetImmediateContext()?;
            context.CopyResource(&staging, &texture);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&raw mut mapped))?;
            let mut pixels = Vec::with_capacity(width as usize * height as usize * 3);
            for y in 0..height as usize {
                let row = std::slice::from_raw_parts(
                    mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize),
                    width as usize * 4,
                );
                pixels.extend(
                    row.as_chunks::<4>()
                        .0
                        .iter()
                        .flat_map(|p| [p[0], p[1], p[2]]),
                );
            }
            context.Unmap(&staging, 0);
            Ok(Frame {
                width,
                height,
                pixels,
            })
        }
    }

    unsafe fn texture(&self, desc: &D3D11_TEXTURE2D_DESC) -> Result<ID3D11Texture2D> {
        let mut texture = None;
        unsafe { self.d3d.CreateTexture2D(desc, None, Some(&mut texture)) }?;
        texture.ok_or_else(|| E_UNEXPECTED.into())
    }

    /// Stops presenting and asks the app to reopen the player.
    fn lose_device(&mut self) {
        self.broken = true;
        notify(self.notify, crate::WM_APP_DEVICE_LOST, self.generation);
    }

    /// Builds the swap chain and visual tree. Nothing is visible until Commit.
    fn create_video(&self, natural: (u32, u32)) -> Result<Video> {
        let fit = cover_fit(self.display, natural);
        log!(
            "Video {}x{} on {}x{}: buffer {}x{}, scale {:.3}, offset {:.0},{:.0}",
            natural.0,
            natural.1,
            self.display.0,
            self.display.1,
            fit.buffer.0,
            fit.buffer.1,
            fit.scale,
            fit.offset.0,
            fit.offset.1
        );
        unsafe {
            let swap_chain = self.factory.CreateSwapChainForComposition(
                &self.d3d,
                &DXGI_SWAP_CHAIN_DESC1 {
                    Width: fit.buffer.0,
                    Height: fit.buffer.1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    Scaling: DXGI_SCALING_STRETCH,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                    AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                    ..Default::default()
                },
                None,
            )?;
            let buffer: IDXGISurface = swap_chain.GetBuffer(0)?;
            let surface: IDirect3DSurface =
                CreateDirect3D11SurfaceFromDXGISurface(&buffer)?.cast()?;

            let scale = self.device.CreateScaleTransform()?;
            scale.SetScaleX2(fit.scale)?;
            scale.SetScaleY2(fit.scale)?;
            let translate = self.device.CreateTranslateTransform()?;
            translate.SetOffsetX2(fit.offset.0)?;
            translate.SetOffsetY2(fit.offset.1)?;
            // A group applies its members in order: scale first, then offset.
            let group = self.device.CreateTransformGroup(&[
                Some(scale.cast::<IDCompositionTransform>()?),
                Some(translate.cast::<IDCompositionTransform>()?),
            ])?;
            self.visual.SetTransform(&group)?;
            self.visual
                .SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)?;
            self.visual.SetContent(&swap_chain)?;
            self.target.SetRoot(&self.visual)?;
            Ok(Video {
                swap_chain,
                surface,
                natural,
                shown: false,
            })
        }
    }

    fn trim(&self) {
        unsafe {
            if let Ok(context) = self.d3d.GetImmediateContext() {
                context.ClearState();
                context.Flush();
            }
            if let Ok(dxgi) = self.d3d.cast::<IDXGIDevice3>() {
                dxgi.Trim();
            }
        }
    }

    fn detach(&self) {
        log!("Frame server cleared the window");
        unsafe {
            let _ = self.target.SetRoot(None::<&IDCompositionVisual>);
            let _ = self.device.Commit();
        }
    }
}

fn natural_size(media: &MediaPlayer) -> Result<(u32, u32)> {
    let session = media.PlaybackSession()?;
    Ok((session.NaturalVideoWidth()?, session.NaturalVideoHeight()?))
}

fn file_uri(path: &Path) -> Result<Uri> {
    let mut input: Vec<_> = path.as_os_str().encode_wide().collect();
    if input.contains(&0) {
        return Err(E_INVALIDARG.into());
    }
    input.push(0);
    let mut output = vec![0; input.len() * 12 + 16];
    let mut capacity = u32::try_from(output.len()).map_err(|_| E_INVALIDARG)?;
    unsafe {
        UrlCreateFromPathW(
            PCWSTR(input.as_ptr()),
            PWSTR(output.as_mut_ptr()),
            &mut capacity,
            0,
        )?;
    }
    let end = output
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(output.len());
    Uri::CreateUri(&HSTRING::from_wide(&output[..end]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_positions_are_not_seeked() {
        assert_eq!(seek_target(TimeSpan { Duration: 0 }), None);
        assert_eq!(seek_target(TimeSpan { Duration: 999_999 }), None);
        let at = TimeSpan {
            Duration: 52_000_000,
        };
        assert_eq!(seek_target(at), Some(at));
    }

    #[test]
    fn time_span_converts_to_duration() {
        let span = TimeSpan {
            Duration: 52_500_000,
        };
        assert_eq!(from_time_span(span), Duration::from_millis(5250));
        assert_eq!(from_time_span(TimeSpan { Duration: -1 }), Duration::ZERO);
    }

    #[test]
    fn swap_chain_is_rebuilt_only_for_a_new_size() {
        assert!(needs_rebuild(None, (1920, 1080)));
        assert!(!needs_rebuild(Some((1920, 1080)), (1920, 1080)));
        assert!(needs_rebuild(Some((1920, 1080)), (1440, 1080)));
    }

    #[test]
    fn same_size_is_identity() {
        let fit = cover_fit((1920, 1080), (1920, 1080));
        assert_eq!(fit.buffer, (1920, 1080));
        assert_eq!(fit.scale, 1.0);
        assert_eq!(fit.offset, (0.0, 0.0));
    }

    #[test]
    fn larger_video_is_downscaled_into_buffer() {
        let fit = cover_fit((1920, 1080), (3840, 2160));
        assert_eq!(fit.buffer, (1920, 1080));
        assert_eq!(fit.scale, 1.0);
    }

    #[test]
    fn narrow_video_crops_top_and_bottom() {
        let fit = cover_fit((1920, 1080), (1440, 1080));
        assert_eq!(fit.buffer, (1440, 1080));
        assert!((fit.scale - 4.0 / 3.0).abs() < 1e-6);
        assert_eq!(fit.offset, (0.0, -180.0));
    }

    #[test]
    fn wide_video_crops_sides() {
        let fit = cover_fit((1920, 1080), (2560, 1080));
        assert_eq!(fit.buffer, (2560, 1080));
        assert_eq!(fit.offset, (-320.0, 0.0));
    }

    #[test]
    fn always_covers() {
        for &(display, video) in &[
            ((1920, 1080), (640, 360)),
            ((2560, 1600), (1920, 1080)),
            ((1366, 768), (1080, 1920)),
            ((3840, 2160), (1279, 721)),
        ] {
            let fit = cover_fit(display, video);
            let shown_w = fit.buffer.0 as f32 * fit.scale;
            let shown_h = fit.buffer.1 as f32 * fit.scale;
            assert!(shown_w + 0.01 >= display.0 as f32, "{display:?} {video:?}");
            assert!(shown_h + 0.01 >= display.1 as f32, "{display:?} {video:?}");
            assert!(fit.offset.0 <= 0.0 && fit.offset.1 <= 0.0);
        }
    }
}
