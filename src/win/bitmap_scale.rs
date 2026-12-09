use super::{AlphaBitmap, Handle, Rect};
use std::{ptr::null_mut, sync::OnceLock};
use windows::Win32::Graphics::{Gdi::HDC, GdiPlus::*};

// PixelFormat32bppPARGB, the top-down premultiplied format used by AlphaBitmap.
const PARGB: i32 = 0x000e_200b;

pub(super) fn draw(bitmap: &AlphaBitmap, dc: Handle, rect: Rect) -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    if !AVAILABLE.get_or_init(|| {
        let mut token = 0;
        let config = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        // The shared GDI+ session lasts for the lifetime of the process.
        unsafe { GdiplusStartup(&mut token, &config, null_mut()) == Ok }
    }) {
        return false;
    }
    // The source wraps the existing DIB data and is disposed before the bitmap can be dropped.
    unsafe {
        let mut graphics = null_mut();
        if GdipCreateFromHDC(HDC(dc as *mut _), &mut graphics) != Ok {
            return false;
        }
        let mut source = null_mut();
        let result = if GdipCreateBitmapFromScan0(
            bitmap.width,
            bitmap.height,
            bitmap.width * 4,
            PARGB,
            Some(bitmap.pixels),
            &mut source,
        ) == Ok
        {
            let mut attributes = null_mut();
            let result = if GdipCreateImageAttributes(&mut attributes) == Ok {
                // Mirror pixels at the image edge so filtering preserves its coverage.
                let result =
                    GdipSetImageAttributesWrapMode(attributes, WrapModeTileFlipXY, 0, false) == Ok
                        && GdipSetPageUnit(graphics, UnitPixel) == Ok
                        && GdipSetPixelOffsetMode(graphics, PixelOffsetModeHalf) == Ok
                        && GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic)
                            == Ok
                        && GdipDrawImageRectRectI(
                            graphics,
                            source.cast(),
                            rect.left,
                            rect.top,
                            rect.width(),
                            rect.height(),
                            0,
                            0,
                            bitmap.width,
                            bitmap.height,
                            UnitPixel,
                            attributes,
                            0,
                            null_mut(),
                        ) == Ok;
                GdipDisposeImageAttributes(attributes);
                result
            } else {
                false
            };
            GdipDisposeImage(source.cast());
            result
        } else {
            false
        };
        GdipDeleteGraphics(graphics);
        result
    }
}
