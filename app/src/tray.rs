//! Notification-area icon. The three icons are drawn in code, so the binary
//! carries no image assets and the build needs no resource compiler.

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject,
};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NIM_SETVERSION, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, DestroyIcon, HICON, ICONINFO, SM_CXSMICON,
};
use windows::core::Result;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Glyph {
    Playing,
    Paused,
    Idle,
}

pub struct Tray {
    hwnd: HWND,
    icons: [HICON; 3],
    glyph: Glyph,
    tip: String,
}

impl Tray {
    pub fn new(hwnd: HWND) -> Result<Self> {
        let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) };
        Ok(Self {
            hwnd,
            icons: [
                draw_icon(size, Glyph::Playing)?,
                draw_icon(size, Glyph::Paused)?,
                draw_icon(size, Glyph::Idle)?,
            ],
            glyph: Glyph::Idle,
            tip: String::new(),
        })
    }

    fn data(&self) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: crate::WM_APP_TRAY,
            hIcon: self.icons[self.glyph as usize],
            ..Default::default()
        };
        copy_text(&mut data.szTip, &self.tip);
        data
    }

    /// Adds the icon. Call again after Explorer restarts.
    pub fn add(&self) -> bool {
        let mut data = self.data();
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            if !Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
                return false;
            }
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            Shell_NotifyIconW(NIM_SETVERSION, &data).as_bool()
        }
    }

    pub fn update(&mut self, glyph: Glyph, tip: &str) {
        if glyph == self.glyph && tip == self.tip {
            return;
        }
        self.glyph = glyph;
        tip.clone_into(&mut self.tip);
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &self.data()) };
    }

    pub fn balloon(&self, title: &str, text: &str) {
        let mut data = self.data();
        data.uFlags |= NIF_INFO;
        data.dwInfoFlags = NIIF_WARNING;
        copy_text(&mut data.szInfoTitle, title);
        copy_text(&mut data.szInfo, text);
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    }

    pub fn remove(&self) {
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &self.data()) };
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
        for icon in self.icons {
            let _ = unsafe { DestroyIcon(icon) };
        }
    }
}

/// Copies `text` into a fixed UTF-16 field, truncating and terminating it.
fn copy_text(field: &mut [u16], text: &str) {
    let capacity = field.len() - 1;
    let mut length = 0;
    for (slot, unit) in field[..capacity].iter_mut().zip(text.encode_utf16()) {
        *slot = unit;
        length += 1;
    }
    field[length] = 0;
}

/// A rounded square with a white glyph, anti-aliased by 4x4 supersampling.
fn draw_icon(size: i32, glyph: Glyph) -> Result<HICON> {
    let n = size.clamp(16, 256);
    let (r, g, b) = match glyph {
        Glyph::Playing => (0xcf, 0x5f, 0x45),
        Glyph::Paused => (0x4f, 0x6b, 0x9a),
        Glyph::Idle => (0x76, 0x76, 0x76),
    };
    let side = n as usize;
    let mut pixels = vec![0u32; side * side];
    for (index, pixel) in pixels.iter_mut().enumerate() {
        let (x, y) = ((index % side) as f32, (index / side) as f32);
        let (mut inside, mut white) = (0u32, 0u32);
        for sample in 0..16 {
            let px = (x + ((sample % 4) as f32 + 0.5) / 4.0) / n as f32;
            let py = (y + ((sample / 4) as f32 + 0.5) / 4.0) / n as f32;
            if in_badge(px, py) {
                inside += 1;
                white += u32::from(in_glyph(glyph, px, py));
            }
        }
        if inside > 0 {
            let mix = |base: u32| (base * (inside - white) + 255 * white) / inside;
            *pixel = ((inside * 255 / 16) << 24) | (mix(r) << 16) | (mix(g) << 8) | mix(b);
        }
    }

    unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: n,
                biHeight: -n,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let color = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u32>(), pixels.len());
        let mask = CreateBitmap(n, n, 1, 1, None);
        let icon = CreateIconIndirect(&ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        });
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        icon
    }
}

fn in_badge(x: f32, y: f32) -> bool {
    const MARGIN: f32 = 0.06;
    const RADIUS: f32 = 0.22;
    let dx = (MARGIN + RADIUS - x)
        .max(x - (1.0 - MARGIN - RADIUS))
        .max(0.0);
    let dy = (MARGIN + RADIUS - y)
        .max(y - (1.0 - MARGIN - RADIUS))
        .max(0.0);
    x >= MARGIN
        && y >= MARGIN
        && x <= 1.0 - MARGIN
        && y <= 1.0 - MARGIN
        && dx * dx + dy * dy <= RADIUS * RADIUS
}

fn in_glyph(glyph: Glyph, x: f32, y: f32) -> bool {
    match glyph {
        Glyph::Paused => {
            (0.29..=0.71).contains(&y) && ((0.32..=0.44).contains(&x) || (0.56..=0.68).contains(&x))
        }
        Glyph::Playing | Glyph::Idle => x >= 0.38 && (y - 0.5).abs() <= (0.74 - x) * 0.61,
    }
}
