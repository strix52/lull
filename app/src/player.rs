use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{
    CloseHandle, E_FAIL, E_INVALIDARG, E_POINTER, HANDLE, HWND, LPARAM, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11CreateDevice, ID3D11Device, ID3D11Multithread,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{BSTR, Error, HRESULT, Interface, PCWSTR, Result, implement};

use crate::log::log;

pub struct Player {
    commands: Sender<Command>,
    worker: Option<JoinHandle<()>>,
}

impl Player {
    /// Opens `path` on a worker thread. A failure after `open` returns posts
    /// `WM_APP_MEDIA_FAILED` with `generation` to `notify`.
    pub fn open(
        hwnd: HWND,
        width: u32,
        height: u32,
        path: &Path,
        notify: HWND,
        generation: usize,
    ) -> Result<Self> {
        if hwnd.is_invalid() || width == 0 || height == 0 {
            return Err(E_INVALIDARG.into());
        }
        let rect = RECT {
            left: 0,
            top: 0,
            right: i32::try_from(width).map_err(|_| Error::from(E_INVALIDARG))?,
            bottom: i32::try_from(height).map_err(|_| Error::from(E_INVALIDARG))?,
        };
        let hwnd = hwnd.0 as usize;
        let notify = notify.0 as usize;
        let path = path.to_owned();
        let (commands, receive) = mpsc::channel();
        let events = commands.clone();
        let (startup, started) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("wallpaper-media".into())
            .spawn(move || {
                if let Err(error) = run(HWND(hwnd as _), rect, &path, events, receive, &startup) {
                    log!("Media Engine error: {error}");
                    // The startup receiver is gone once open() has returned.
                    if startup.send(Err(error)).is_err() {
                        let _ = unsafe {
                            PostMessageW(
                                Some(HWND(notify as _)),
                                crate::WM_APP_MEDIA_FAILED,
                                WPARAM(generation),
                                LPARAM(0),
                            )
                        };
                    }
                }
            })
            .map_err(Error::from)?;
        let player = Self {
            commands,
            worker: Some(worker),
        };
        started.recv().map_err(|_| disconnected())??;
        Ok(player)
    }

    pub fn set_paused(&self, paused: bool) -> Result<()> {
        let (reply, result) = mpsc::channel();
        self.commands
            .send(Command::Pause(paused, reply))
            .map_err(|_| disconnected())?;
        result.recv().map_err(|_| disconnected())?
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn disconnected() -> Error {
    Error::new(E_FAIL, "Media renderer stopped")
}

enum Command {
    Metadata,
    MediaError { code: usize, status: HRESULT },
    Pause(bool, Sender<Result<()>>),
    Stop,
}

#[implement(IMFMediaEngineNotify)]
struct Notify(Sender<Command>);

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, param1: usize, param2: u32) -> Result<()> {
        // Queue only the events we need. Calling the engine here can deadlock.
        let command = match MF_MEDIA_ENGINE_EVENT(event as i32) {
            MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA => Command::Metadata,
            MF_MEDIA_ENGINE_EVENT_ERROR => Command::MediaError {
                code: param1,
                status: HRESULT(param2 as i32),
            },
            _ => return Ok(()),
        };
        let _ = self.0.send(command);
        Ok(())
    }
}

fn run(
    hwnd: HWND,
    rect: RECT,
    path: &Path,
    events: Sender<Command>,
    receive: Receiver<Command>,
    startup: &Sender<Result<()>>,
) -> Result<()> {
    // The worker owns all playback interfaces and serializes callbacks and controls.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let _apartment = Apartment;
    unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL)? };
    let _platform = MediaFoundation;

    let device = create_device()?;
    let engine = create_engine(&device, events)?;
    let engine_ex: IMFMediaEngineEx = engine.0.cast()?;
    let mut filename: Vec<u16> = path.as_os_str().encode_wide().collect();
    if filename.contains(&0) {
        return Err(E_INVALIDARG.into());
    }
    let name = BSTR::from_wide(&filename);
    filename.push(0);
    unsafe {
        let stream = MFCreateFile(
            MF_ACCESSMODE_READ,
            MF_OPENMODE_FAIL_IF_NOT_EXIST,
            MF_FILEFLAGS_NONE,
            PCWSTR(filename.as_ptr()),
        )?;
        engine.0.SetPreload(MF_MEDIA_ENGINE_PRELOAD_AUTOMATIC)?;
        engine.0.SetLoop(true)?;
        engine_ex.SetSourceFromByteStream(&stream, &name)?;
    }

    startup.send(Ok(())).map_err(|_| disconnected())?;
    let mut composition = None;
    let mut paused = false;
    while let Ok(command) = receive.recv() {
        match command {
            Command::Metadata if composition.is_none() => {
                composition = Some(Composition::attach(hwnd, &rect, &device, &engine_ex)?);
                if !paused {
                    unsafe { engine.0.Play()? };
                }
                log!("Media Engine ready");
            }
            Command::Metadata => {}
            Command::MediaError { code, status } => {
                let failure = if status.is_err() { status } else { E_FAIL };
                return Err(Error::new(
                    failure,
                    format!("Media Engine error {code}, HRESULT {status:?}"),
                ));
            }
            Command::Pause(requested, reply) => {
                let result = if composition.is_none() || paused == requested {
                    Ok(())
                } else if requested {
                    unsafe { engine.0.Pause() }
                } else {
                    unsafe { engine.0.Play() }
                };
                if result.is_ok() {
                    paused = requested;
                }
                let _ = reply.send(result);
            }
            Command::Stop => break,
        }
    }
    Ok(())
}

pub(crate) fn create_device() -> Result<ID3D11Device> {
    unsafe {
        let mut device = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            Default::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
        let device = device.ok_or(E_POINTER)?;
        let multithread: ID3D11Multithread = device.cast()?;
        let _ = multithread.SetMultithreadProtected(true);
        Ok(device)
    }
}

fn create_engine(device: &ID3D11Device, events: Sender<Command>) -> Result<MediaEngine> {
    unsafe {
        let (mut reset_token, mut manager) = (0, None);
        MFCreateDXGIDeviceManager(&mut reset_token, &mut manager)?;
        let manager = manager.ok_or(E_POINTER)?;
        manager.ResetDevice(device, reset_token)?;

        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 3)?;
        let attributes = attributes.ok_or(E_POINTER)?;
        let notify: IMFMediaEngineNotify = Notify(events).into();
        attributes.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
        attributes.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager)?;
        attributes.SetGUID(
            &MF_MEDIA_ENGINE_BROWSER_COMPATIBILITY_MODE,
            &MF_MEDIA_ENGINE_BROWSER_COMPATIBILITY_MODE_IE_EDGE,
        )?;
        let factory: IMFMediaEngineClassFactory =
            CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
        Ok(MediaEngine(factory.CreateInstance(
            MF_MEDIA_ENGINE_FORCEMUTE.0 as u32,
            &attributes,
        )?))
    }
}

struct Composition {
    device: IDCompositionDevice,
    target: IDCompositionTarget,
    _surface_handle: SurfaceHandle,
}

impl Composition {
    fn attach(
        hwnd: HWND,
        rect: &RECT,
        device: &ID3D11Device,
        engine: &IMFMediaEngineEx,
    ) -> Result<Self> {
        unsafe {
            if !engine.HasVideo().as_bool() {
                return Err(Error::new(E_FAIL, "Media file has no video track"));
            }
            // MediaEngineDCompWin32Sample enables this mode once metadata is available.
            engine.EnableWindowlessSwapchainMode(true)?;
            engine.UpdateVideoStream(None, Some(rect), None)?;
            let handle = engine.GetVideoSwapchainHandle()?;
            if handle.is_invalid() {
                return Err(Error::new(
                    E_FAIL,
                    "Media Engine returned no video swap chain",
                ));
            }
            let surface_handle = SurfaceHandle(handle);
            let dxgi_device: IDXGIDevice = device.cast()?;
            let device: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)?;
            let target = device.CreateTargetForHwnd(hwnd, true)?;
            let surface = device.CreateSurfaceFromHandle(surface_handle.0)?;
            let visual = device.CreateVisual()?;
            visual.SetContent(&surface)?;
            target.SetRoot(&visual)?;
            let composition = Self {
                device,
                target,
                _surface_handle: surface_handle,
            };
            composition.device.Commit()?;
            Ok(composition)
        }
    }
}

impl Drop for Composition {
    fn drop(&mut self) {
        unsafe {
            let _ = self.target.SetRoot(None::<&IDCompositionVisual>);
            let _ = self.device.Commit();
        }
    }
}

struct SurfaceHandle(HANDLE);

impl Drop for SurfaceHandle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct MediaEngine(IMFMediaEngine);

impl Drop for MediaEngine {
    fn drop(&mut self) {
        let _ = unsafe { self.0.Shutdown() };
    }
}

struct MediaFoundation;

impl Drop for MediaFoundation {
    fn drop(&mut self) {
        let _ = unsafe { MFShutdown() };
    }
}

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}
