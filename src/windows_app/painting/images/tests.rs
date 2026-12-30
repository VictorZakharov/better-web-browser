//! Windowless native pixel contracts. No browser or visible window is launched.
use super::*;
use crate::windows_app::paint_primitives::{bitmap_info, fill_color_rect};
use std::ptr::null_mut;

/// Whether each column of a white 60×20 surface was painted on after `paint` ran.
unsafe fn painted_columns(paint: impl FnOnce(Hdc)) -> [bool; 60] {
    let image = DecodedImage {
        width: 60,
        height: 20,
        bgra: vec![0; 60 * 20 * 4].into(),
    };
    let dc = CreateCompatibleDC(null_mut());
    let mut pixels = null_mut();
    let bitmap = CreateDIBSection(dc, &bitmap_info(&image), 0, &mut pixels, null_mut(), 0);
    assert!(!dc.is_null() && !bitmap.is_null() && !pixels.is_null());
    let previous = SelectObject(dc, bitmap);
    let all = Rect {
        left: 0,
        top: 0,
        right: 60,
        bottom: 20,
    };
    fill_color_rect(dc, &all, 0xffffff);
    paint(dc);
    GdiFlush();
    let bytes = std::slice::from_raw_parts(pixels.cast::<u8>(), 60 * 20 * 4);
    let columns = std::array::from_fn(|x| (0..20).any(|y| bytes[(y * 60 + x) * 4 + 1] != 255));
    SelectObject(dc, previous);
    DeleteObject(bitmap);
    DeleteDC(dc);
    columns
}

#[test]
fn alternative_text_stays_inside_the_images_box() {
    let region = Rect {
        left: 10,
        top: 0,
        right: 28,
        bottom: 18,
    };
    let columns =
        unsafe { painted_columns(|dc| paint_alternative_text(dc, "Founder badge MMMMMM", region)) };
    assert!(columns[10..28].contains(&true));
    assert!(!columns[..10].contains(&true) && !columns[28..].contains(&true));
}
