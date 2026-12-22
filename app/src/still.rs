//! Sets a frame of the video as the ordinary Windows wallpaper, so the desktop
//! looks the same before Sundown starts and after it exits.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{E_FAIL, GENERIC_WRITE};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat24bppBGR,
    IWICImagingFactory, WICBitmapEncoderNoCache,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Shell::{
    DESKTOP_WALLPAPER_POSITION, DWPOS_FILL, DesktopWallpaper, IDesktopWallpaper,
};
use windows::core::{Error, HSTRING, PCWSTR, Result, w};

use crate::config;

/// One video frame: tightly packed 24-bit BGR rows, top row first.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// The wallpaper that was there before, for `restore`.
pub struct Original {
    pub path: PathBuf,
    pub position: i32,
}

fn desktop_wallpaper() -> Result<IDesktopWallpaper> {
    unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }
}

fn current(wallpaper: &IDesktopWallpaper) -> Result<PathBuf> {
    unsafe {
        let name = wallpaper.GetWallpaper(PCWSTR::null())?;
        if name.is_null() {
            return Ok(PathBuf::new());
        }
        let path = PathBuf::from(OsString::from_wide(name.as_wide()));
        CoTaskMemFree(Some(name.0 as _));
        Ok(path)
    }
}

/// True for the files that `save` writes.
fn is_still(path: &Path) -> bool {
    let folder = path.parent();
    (folder == config::dir().as_deref() || folder == config::old_dir().as_deref())
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("still-") && name.ends_with(".png"))
}

/// True unless Windows Settings says the background is a picture. 1 is a solid
/// color, 2 a slideshow and 3 Spotlight. The value is absent until it is changed.
fn is_managed_by_windows() -> bool {
    let (mut kind, mut size) = (0u32, 4u32);
    let found = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Wallpapers"),
            w!("BackgroundType"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut kind).cast()),
            Some(&raw mut size),
        )
    }
    .is_ok();
    found && kind != 0
}

/// Makes `frame` the Windows wallpaper. Returns the wallpaper it replaced, or
/// `None` when that was an earlier still.
pub fn set(frame: &Frame) -> Result<Option<Original>> {
    let dir = config::dir().ok_or_else(|| Error::new(E_FAIL, "APPDATA is not set"))?;
    let wallpaper = desktop_wallpaper()?;
    let before = current(&wallpaper)?;
    let original = if is_still(&before) {
        None
    } else if is_managed_by_windows() || !before.is_file() {
        return Err(Error::new(
            E_FAIL,
            "The Windows background is not a single picture, so Sundown could not restore it later",
        ));
    } else {
        Some(Original {
            path: before.clone(),
            position: unsafe { wallpaper.GetPosition() }?.0,
        })
    };
    // A new name each time: Windows may not reload a path it already shows.
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let path = dir.join(format!("still-{stamp}.png"));
    let applied = save(frame, &path).and_then(|()| unsafe {
        wallpaper.SetWallpaper(PCWSTR::null(), &HSTRING::from(path.as_path()))?;
        wallpaper.SetPosition(DWPOS_FILL)
    });
    if let Err(error) = applied {
        if current(&wallpaper).is_ok_and(|now| now != path) {
            let _ = std::fs::remove_file(&path);
        }
        return Err(error);
    }
    if is_still(&before) {
        let _ = std::fs::remove_file(before);
    }
    Ok(original)
}

/// Puts `original` back. Leaves a wallpaper the user chose since then alone and
/// returns false.
pub fn restore(original: &Original) -> Result<bool> {
    let wallpaper = desktop_wallpaper()?;
    let still = current(&wallpaper)?;
    if !is_still(&still) {
        return Ok(false);
    }
    if !original.path.is_file() {
        return Err(Error::new(
            E_FAIL,
            format!("File not found: {}", original.path.display()),
        ));
    }
    unsafe {
        wallpaper.SetWallpaper(PCWSTR::null(), &HSTRING::from(original.path.as_path()))?;
        wallpaper.SetPosition(DESKTOP_WALLPAPER_POSITION(original.position))?;
    }
    let _ = std::fs::remove_file(still);
    Ok(true)
}

fn save(frame: &Frame, path: &Path) -> Result<()> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(path), GENERIC_WRITE.0)?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut output = None;
        encoder.CreateNewFrame(&mut output, std::ptr::null_mut())?;
        let output = output.ok_or(E_FAIL)?;
        output.Initialize(None)?;
        output.SetSize(frame.width, frame.height)?;
        let mut format = GUID_WICPixelFormat24bppBGR;
        output.SetPixelFormat(&mut format)?;
        if format != GUID_WICPixelFormat24bppBGR {
            return Err(E_FAIL.into());
        }
        output.WritePixels(frame.height, frame.width * 3, &frame.pixels)?;
        output.Commit()?;
        encoder.Commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_sundown_stills_are_recognised() {
        let dir = config::dir().unwrap();
        assert!(is_still(&dir.join("still-123.png")));
        assert!(!is_still(&dir.join("other.png")));
        assert!(!is_still(Path::new(r"D:\Pictures\still-123.png")));
        assert!(!is_still(Path::new("")));
    }
}
