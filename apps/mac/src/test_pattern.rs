//! A moving pattern for checking the panel without Screen Recording permission.
#![allow(unsafe_code)]

use std::ptr::{NonNull, null_mut};

use objc2_core_foundation::CFRetained;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferCreate, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVPixelFormatType_32BGRA,
};

/// Corners: top left red, top right green, bottom left blue, bottom right white.
fn color(x: usize, y: usize, w: usize, h: usize, frame: usize) -> [u8; 4] {
    let (left, right) = (x < 100, x >= w - 100);
    let (top, bottom) = (y < 100, y >= h - 100);
    let square = (x + w - frame * 8 % w) % w < 80 && y.abs_diff(h / 2) < 40;
    let [r, g, b] = match () {
        () if top && left => [255, 0, 0],
        () if top && right => [0, 255, 0],
        () if bottom && left => [0, 0, 255],
        () if bottom && right => [255, 255, 255],
        () if square => [255, 153, 0],
        () => [20, 60, 70],
    };
    [b, g, r, 255]
}

pub fn draw(w: u16, h: u16, frame: usize) -> Result<CFRetained<CVPixelBuffer>, String> {
    let (w, h) = (usize::from(w), usize::from(h));
    // SAFETY: the buffer is locked while written, and `row * h` is its size.
    unsafe {
        let mut buffer = null_mut();
        let status = CVPixelBufferCreate(None, w, h, kCVPixelFormatType_32BGRA, None, NonNull::from(&mut buffer));
        let buffer = NonNull::new(buffer).ok_or_else(|| format!("no pixel buffer ({status})"))?;
        let buffer = CFRetained::from_raw(buffer);
        CVPixelBufferLockBaseAddress(&buffer, CVPixelBufferLockFlags(0));
        let row = CVPixelBufferGetBytesPerRow(&buffer);
        let base = CVPixelBufferGetBaseAddress(&buffer).cast::<u8>();
        let pixels = std::slice::from_raw_parts_mut(base, row * h);
        for (y, line) in pixels.chunks_exact_mut(row).enumerate() {
            for (x, pixel) in line.as_chunks_mut::<4>().0.iter_mut().take(w).enumerate() {
                *pixel = color(x, y, w, h, frame);
            }
        }
        CVPixelBufferUnlockBaseAddress(&buffer, CVPixelBufferLockFlags(0));
        Ok(buffer)
    }
}
