//! Experimental DirectWrite/Direct2D text renderer for the taskbar strip.
//!
//! This is an independent implementation using Microsoft's public Win32
//! Direct2D/DirectWrite APIs. It renders each text run through a
//! `IDWriteTextLayout` into a GDI-compatible Direct2D DC render target backed
//! by a 32-bit DIB, then returns the premultiplied BGRA pixels for compositing
//! into the taskbar strip's own layered buffer. It replaces only text
//! rasterization; layout metrics remain in taskbar_strip.rs.

use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_NO_SNAP, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE, D2D1_TEXT_ANTIALIAS_MODE_DEFAULT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Factory,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory, IDWriteFactory,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::PCWSTR;
use windows_numerics::Vector2;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, SelectObject,
};

pub struct TextRun {
    pub text: String,
    pub x: i32,
    pub y: i32,
    /// Right edge of the layout rectangle (origin is x/y).
    pub right: i32,
    pub height: i32,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

use std::cell::RefCell;

struct DwCache {
    dwrite: IDWriteFactory,
    target: windows::Win32::Graphics::Direct2D::ID2D1DCRenderTarget,
    format: Option<(
        String,
        i32,
        windows::Win32::Graphics::DirectWrite::IDWriteTextFormat,
    )>,
}

thread_local! {
    static DW_CACHE: RefCell<Option<DwCache>> = const { RefCell::new(None) };
}

/// Render all runs and return `(w*h*4)` premultiplied BGRA pixels.
/// `font_size_px` is in device pixels (the target uses 96 DPI, so DIP == px).
/// DirectWrite/Direct2D factories, the DC render target and the text format
/// are cached per taskbar thread; only BindDC/brush/layout work repeats.
pub fn render_runs(
    width: i32,
    height: i32,
    font_family: &str,
    font_size_px: i32,
    rgb: (u8, u8, u8),
    grayscale: bool,
    runs: &[TextRun],
) -> Option<Vec<u8>> {
    if width <= 0 || height <= 0 {
        return None;
    }
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
    }
    DW_CACHE.with(|cell| unsafe {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            let factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let target = factory.CreateDCRenderTarget(&props).ok()?;
            *slot = Some(DwCache {
                dwrite,
                target,
                format: None,
            });
        }
        let cache = slot.as_mut()?;
        let need_format = match &cache.format {
            Some((family, size, _)) => family != font_family || *size != font_size_px,
            None => true,
        };
        if need_format {
            let face = wide(font_family);
            let locale = wide("");
            let format = cache
                .dwrite
                .CreateTextFormat(
                    PCWSTR(face.as_ptr()),
                    None,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    font_size_px as f32,
                    PCWSTR(locale.as_ptr()),
                )
                .ok()?;
            format
                .SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)
                .ok()?;
            format
                .SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)
                .ok()?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP).ok()?;
            cache.format = Some((font_family.to_string(), font_size_px, format));
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let mem = CreateCompatibleDC(std::ptr::null_mut());
        let bmp = CreateDIBSection(
            mem,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if mem.is_null() || bmp.is_null() || bits.is_null() {
            if !bmp.is_null() {
                DeleteObject(bmp as _);
            }
            if !mem.is_null() {
                DeleteDC(mem);
            }
            return None;
        }
        let old = SelectObject(mem, bmp as _);
        std::ptr::write_bytes(bits as *mut u8, 0, (width * height * 4) as usize);
        let dc = windows::Win32::Graphics::Gdi::HDC(mem as _);
        let rect = windows::Win32::Foundation::RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        if cache.target.BindDC(dc, &rect).is_err() {
            SelectObject(mem, old);
            DeleteObject(bmp as _);
            DeleteDC(mem);
            return None;
        }
        cache.target.SetTextAntialiasMode(if grayscale {
            D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE
        } else {
            D2D1_TEXT_ANTIALIAS_MODE_DEFAULT
        });
        let clear = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };
        cache.target.BeginDraw();
        cache.target.Clear(Some(&clear));
        let color = D2D1_COLOR_F {
            r: rgb.0 as f32 / 255.0,
            g: rgb.1 as f32 / 255.0,
            b: rgb.2 as f32 / 255.0,
            a: 1.0,
        };
        let brush = match cache.target.CreateSolidColorBrush(&color, None) {
            Ok(brush) => brush,
            Err(_) => {
                let _ = cache.target.EndDraw(None, None);
                SelectObject(mem, old);
                DeleteObject(bmp as _);
                DeleteDC(mem);
                return None;
            }
        };
        let options = D2D1_DRAW_TEXT_OPTIONS_NO_SNAP | D2D1_DRAW_TEXT_OPTIONS_CLIP;
        let format = &cache.format.as_ref()?.2;
        for run in runs {
            let layout_width = (run.right - run.x).max(1) as f32;
            let layout_height = run.height.max(1) as f32;
            let utf16: Vec<u16> = run.text.encode_utf16().collect();
            let layout = cache
                .dwrite
                .CreateTextLayout(&utf16, format, layout_width, layout_height)
                .ok()?;
            cache.target.DrawTextLayout(
                Vector2 {
                    X: run.x as f32,
                    Y: run.y as f32,
                },
                &layout,
                &brush,
                options,
            );
        }
        let end = cache.target.EndDraw(None, None);
        let result = if end.is_ok() {
            Some(
                std::slice::from_raw_parts(bits as *const u8, (width * height * 4) as usize)
                    .to_vec(),
            )
        } else {
            None
        };
        drop(brush);
        SelectObject(mem, old);
        DeleteObject(bmp as _);
        DeleteDC(mem);
        result
    })
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directwrite_renders_visible_text_and_can_save_preview() {
        let runs = vec![
            TextRun {
                text: "T88 93%".into(),
                x: 8,
                y: 0,
                right: 90,
                height: 16,
            },
            TextRun {
                text: "VT9 PRO 54%".into(),
                x: 8,
                y: 16,
                right: 110,
                height: 16,
            },
        ];
        for grayscale in [false, true] {
            let pixels = render_runs(
                140,
                32,
                "Microsoft YaHei",
                12,
                (31, 31, 31),
                grayscale,
                &runs,
            )
            .expect("DirectWrite render");
            assert_eq!(pixels.len(), 140 * 32 * 4);
            let chunks = pixels.as_chunks::<4>().0;
            assert!(chunks.iter().any(|p| p[3] > 0), "text should produce alpha");
            assert!(chunks.iter().any(|p| p[0] > 0 || p[1] > 0 || p[2] > 0));
            let partial: Vec<_> = chunks.iter().filter(|p| p[3] > 0 && p[3] < 255).collect();
            assert!(!partial.is_empty(), "expected antialiased edge pixels");
            assert!(
                partial
                    .iter()
                    .all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]),
                "D2D output should be premultiplied BGRA"
            );

            // Composite on a light taskbar-like background for visual review.
            let mut canvas = image::RgbaImage::new(140, 32);
            for (i, px) in canvas.pixels_mut().enumerate() {
                let p = &pixels[i * 4..i * 4 + 4];
                let a = p[3] as u32;
                let inv = 255 - a;
                px[0] = (p[2] as u32 + 232 * inv / 255).min(255) as u8;
                px[1] = (p[1] as u32 + 234 * inv / 255).min(255) as u8;
                px[2] = (p[0] as u32 + 242 * inv / 255).min(255) as u8;
                px[3] = 255;
            }
            let name = if grayscale {
                "taskbar-dwrite-grayscale.png"
            } else {
                "taskbar-dwrite-default.png"
            };
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("target")
                .join(name);
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            canvas.save(&path).unwrap();
        }
    }
}
