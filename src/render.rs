//! Direct2D drawing into an in-memory bitmap. The same code feeds the layered
//! windows and the offscreen preview.

use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{GENERIC_READ, SIZE};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};

use crate::layout;
use crate::system::Status;

pub const BAR_HEIGHT: f32 = 28.0;

pub enum Icon {
    Image(IWICBitmap),
    Launchpad,
    Settings,
}

pub struct Renderer {
    d2d: ID2D1Factory,
    wic: IWICImagingFactory,
    dwrite: IDWriteFactory,
    font: HSTRING,
}

fn color(rgb: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((rgb >> 16) & 255) as f32 / 255.0,
        g: ((rgb >> 8) & 255) as f32 / 255.0,
        b: (rgb & 255) as f32 / 255.0,
        a,
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: rect(x, y, w, h), radiusX: r, radiusY: r }
}

impl Renderer {
    pub fn new() -> Result<Self> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let font = pick_font(&dwrite);
            Ok(Self { d2d, wic, dwrite, font })
        }
    }

    pub fn font_name(&self) -> String {
        self.font.to_string()
    }

    /// Loads the shell icon for a file or a `shell:` item.
    pub fn shell_icon(&self, path: &str) -> Result<Icon> {
        unsafe {
            let item: IShellItemImageFactory =
                SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
            let bitmap =
                item.GetImage(SIZE { cx: 256, cy: 256 }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)?;
            let image = self.wic.CreateBitmapFromHBITMAP(bitmap, None, WICBitmapUsePremultipliedAlpha);
            let _ = windows::Win32::Graphics::Gdi::DeleteObject(bitmap);
            Ok(Icon::Image(image?))
        }
    }

    /// Loads a user supplied PNG from the icon folder, if it is there.
    pub fn file_icon(&self, name: &str) -> Option<Icon> {
        let home = std::env::var_os("USERPROFILE")?;
        let path = std::path::Path::new(&home).join("Documents/glaze-zasoby/icons").join(name);
        unsafe {
            let decoder = self
                .wic
                .CreateDecoderFromFilename(
                    &HSTRING::from(path.as_os_str()),
                    None,
                    GENERIC_READ,
                    WICDecodeMetadataCacheOnDemand,
                )
                .ok()?;
            let converter = self.wic.CreateFormatConverter().ok()?;
            converter
                .Initialize(
                    &decoder.GetFrame(0).ok()?,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )
                .ok()?;
            let bitmap = self.wic.CreateBitmapFromSource(&converter, WICBitmapCacheOnLoad).ok()?;
            Some(Icon::Image(bitmap))
        }
    }

    /// Creates a transparent canvas of `w` x `h` DIPs and runs `draw` on it.
    fn canvas(
        &self,
        w: f32,
        h: f32,
        scale: f32,
        draw: impl FnOnce(&ID2D1RenderTarget) -> Result<()>,
    ) -> Result<IWICBitmap> {
        unsafe {
            let bitmap = self.wic.CreateBitmap(
                (w * scale).ceil() as u32,
                (h * scale).ceil() as u32,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapCacheOnLoad,
            )?;
            let properties = D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0 * scale,
                dpiY: 96.0 * scale,
                ..Default::default()
            };
            let target = self.d2d.CreateWicBitmapRenderTarget(&bitmap, &properties)?;
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            target.BeginDraw();
            target.Clear(Some(&color(0, 0.0)));
            let drawn = draw(&target);
            target.EndDraw(None, None)?;
            drawn?;
            Ok(bitmap)
        }
    }

    unsafe fn text(
        &self,
        t: &ID2D1RenderTarget,
        text: &str,
        area: D2D_RECT_F,
        size: f32,
        align: DWRITE_TEXT_ALIGNMENT,
        brush: &ID2D1SolidColorBrush,
    ) -> Result<()> {
        let format = self.dwrite.CreateTextFormat(
            &self.font,
            None,
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-us"),
        )?;
        format.SetTextAlignment(align)?;
        format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        t.DrawText(&wide, &format, &area, brush, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        Ok(())
    }

    pub fn bar(&self, width: f32, scale: f32, status: &Status) -> Result<IWICBitmap> {
        self.canvas(width, BAR_HEIGHT, scale, |t| unsafe {
            let glass = t.CreateSolidColorBrush(&color(0x0b0d10, 0.62), None)?;
            let white = t.CreateSolidColorBrush(&color(0xffffff, 0.95), None)?;
            let edge = t.CreateSolidColorBrush(&color(0xffffff, 0.14), None)?;
            t.FillRectangle(&rect(0.0, 0.0, width, BAR_HEIGHT), &glass);
            t.FillRectangle(&rect(0.0, BAR_HEIGHT - 1.0, width, 1.0), &edge);

            let line = rect(0.0, 0.0, width, BAR_HEIGHT);
            // U+F8FF is the Apple logo in SF Pro. Other fonts have no glyph.
            let logo = if self.font.to_string().starts_with("SF Pro") { "\u{F8FF}" } else { "●" };
            let at = |x: f32, w: f32| D2D_RECT_F { left: x, right: x + w, ..line };
            self.text(t, logo, at(14.0, 24.0), 15.0, DWRITE_TEXT_ALIGNMENT_CENTER, &white)?;
            self.text(t, &status.date, at(52.0, 160.0), 13.0, DWRITE_TEXT_ALIGNMENT_LEADING, &white)?;

            let mut right = Vec::new();
            if let Some(v) = status.volume {
                right.push(format!("VOL {v}"));
            }
            if let Some((percent, ac)) = status.battery {
                right.push(format!("{percent}%{}", if ac { " AC" } else { "" }));
            }
            right.push(status.time.clone());
            self.text(t, &right.join("     "), at(width - 416.0, 400.0), 13.0, DWRITE_TEXT_ALIGNMENT_TRAILING, &white)
        })
    }

    /// `icons` pairs each icon with whether its app is running.
    pub fn dock(
        &self,
        width: f32,
        scale: f32,
        geometry: &layout::Dock,
        icons: &[(&Icon, bool)],
        label: Option<(usize, &str)>,
    ) -> Result<IWICBitmap> {
        let height = layout::WINDOW_HEIGHT;
        self.canvas(width, height, scale, |t| unsafe {
            let glass = t.CreateSolidColorBrush(&color(0x2a3040, 0.55), None)?;
            let edge = t.CreateSolidColorBrush(&color(0xffffff, 0.28), None)?;
            let white = t.CreateSolidColorBrush(&color(0xffffff, 0.95), None)?;
            let top = height - layout::BOTTOM_MARGIN - layout::PANEL_HEIGHT;
            let panel = rounded(geometry.panel_x, top, geometry.panel_width, layout::PANEL_HEIGHT, 22.0);
            t.FillRoundedRectangle(&panel, &glass);
            t.DrawRoundedRectangle(&panel, &edge, 1.0, None);
            if let Some(x) = geometry.separator_x {
                t.FillRectangle(&rect(x, top + 12.0, 1.0, layout::PANEL_HEIGHT - 24.0), &edge);
            }

            let baseline = height - layout::BOTTOM_MARGIN - layout::PAD - 4.0;
            for (slot, (icon, running)) in geometry.slots.iter().zip(icons) {
                self.icon(t, icon, rect(slot.x, baseline - slot.size, slot.size, slot.size))?;
                if *running {
                    let dot = D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: slot.x + slot.size / 2.0, y: baseline + 5.0 },
                        radiusX: 2.0,
                        radiusY: 2.0,
                    };
                    t.FillEllipse(&dot, &white);
                }
            }

            if let Some((index, name)) = label {
                if let Some(slot) = geometry.slots.get(index) {
                    let w = name.chars().count() as f32 * 7.5 + 24.0;
                    let x = slot.x + slot.size / 2.0 - w / 2.0;
                    let y = baseline - slot.size - 32.0;
                    let bubble = rounded(x, y, w, 24.0, 8.0);
                    let dark = t.CreateSolidColorBrush(&color(0x14161b, 0.88), None)?;
                    t.FillRoundedRectangle(&bubble, &dark);
                    t.DrawRoundedRectangle(&bubble, &edge, 1.0, None);
                    self.text(t, name, bubble.rect, 13.0, DWRITE_TEXT_ALIGNMENT_CENTER, &white)?;
                }
            }
            Ok(())
        })
    }

    unsafe fn icon(&self, t: &ID2D1RenderTarget, icon: &Icon, area: D2D_RECT_F) -> Result<()> {
        let size = area.right - area.left;
        let unit = size / 48.0;
        let (x, y) = (area.left, area.top);
        match icon {
            Icon::Image(source) => {
                let bitmap = t.CreateBitmapFromWicBitmap(source, None)?;
                t.DrawBitmap(&bitmap, Some(&area), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
            // Fallback drawings for when the icon files are missing.
            Icon::Launchpad => {
                let back = t.CreateSolidColorBrush(&color(0xd9dde6, 1.0), None)?;
                t.FillRoundedRectangle(&rounded(x, y, size, size, size * 0.23), &back);
                let colors = [0xff5f57, 0xfebc2e, 0x28c840, 0x0a84ff, 0xbf5af2, 0xff375f, 0x64d2ff, 0xff9f0a, 0x30d158];
                for (i, rgb) in colors.iter().enumerate() {
                    let dot = t.CreateSolidColorBrush(&color(*rgb, 1.0), None)?;
                    let cx = x + (9.0 + (i % 3) as f32 * 11.0) * unit;
                    let cy = y + (9.0 + (i / 3) as f32 * 11.0) * unit;
                    t.FillRoundedRectangle(&rounded(cx, cy, 8.0 * unit, 8.0 * unit, 2.5 * unit), &dot);
                }
            }
            Icon::Settings => {
                let back = t.CreateSolidColorBrush(&color(0x2c2f36, 1.0), None)?;
                let white = t.CreateSolidColorBrush(&color(0xffffff, 0.92), None)?;
                t.FillRoundedRectangle(&rounded(x, y, size, size, size * 0.23), &back);
                for (row, knob) in [(14.0, 18.0), (24.0, 31.0), (34.0, 22.0)] {
                    t.FillRectangle(&rect(x + 10.0 * unit, y + (row - 1.0) * unit, 28.0 * unit, 2.0 * unit), &white);
                    let dot = D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: x + knob * unit, y: y + row * unit },
                        radiusX: 4.0 * unit,
                        radiusY: 4.0 * unit,
                    };
                    t.FillEllipse(&dot, &white);
                }
            }
        }
        Ok(())
    }

    /// Writes a preview of the bar and dock over a plain dark backdrop.
    pub fn save_preview(&self, path: &str, width: f32, bar: &IWICBitmap, dock: &IWICBitmap) -> Result<()> {
        let height = 320.0;
        let image = self.canvas(width, height, 1.0, |t| unsafe {
            let backdrop = t.CreateSolidColorBrush(&color(0x3b4a63, 1.0), None)?;
            t.FillRectangle(&rect(0.0, 0.0, width, height), &backdrop);
            for (source, y, h) in [
                (bar, 0.0, BAR_HEIGHT),
                (dock, height - layout::WINDOW_HEIGHT, layout::WINDOW_HEIGHT),
            ] {
                let bitmap = t.CreateBitmapFromWicBitmap(source, None)?;
                t.DrawBitmap(&bitmap, Some(&rect(0.0, y, width, h)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
            Ok(())
        })?;
        unsafe {
            let stream = self.wic.CreateStream()?;
            stream.InitializeFromFilename(PCWSTR(HSTRING::from(path).as_ptr()), 0x4000_0000)?;
            let encoder = self.wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let mut frame = None;
            encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
            let frame = frame.expect("CreateNewFrame succeeded");
            frame.Initialize(None)?;
            frame.WriteSource(&image, std::ptr::null())?;
            frame.Commit()?;
            encoder.Commit()
        }
    }
}

/// SF Pro when it is installed, otherwise the Windows UI font.
unsafe fn pick_font(dwrite: &IDWriteFactory) -> HSTRING {
    let mut fonts = None;
    if dwrite.GetSystemFontCollection(&mut fonts, false).is_ok() {
        if let Some(fonts) = fonts {
            for name in ["SF Pro Text", "SF Pro Display", "SF Pro"] {
                let (mut index, mut found) = (0, Default::default());
                let wide = HSTRING::from(name);
                if fonts.FindFamilyName(&wide, &mut index, &mut found).is_ok() && found.as_bool() {
                    return wide;
                }
            }
        }
    }
    HSTRING::from("Segoe UI Variable Text")
}
