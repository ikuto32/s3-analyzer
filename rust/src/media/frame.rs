//! BGR frame buffers, rectangle crops and the colour statistics the detectors rely on.

use serde::{Deserialize, Serialize};

/// Axis-aligned rectangle in pixel coordinates (x2/y2 exclusive).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x1: i32,
    pub y1: i32,
    pub x2: i32,
    pub y2: i32,
}

impl Rect {
    pub const fn new(x1: i32, y1: i32, x2: i32, y2: i32) -> Self {
        Rect { x1, y1, x2, y2 }
    }

    pub fn width(&self) -> i32 {
        self.x2 - self.x1
    }

    pub fn height(&self) -> i32 {
        self.y2 - self.y1
    }

    /// Scale from the 1280x720 reference frame to a frame of the given size.
    pub fn scaled(&self, sx: f64, sy: f64) -> Rect {
        Rect::new(
            (self.x1 as f64 * sx).round() as i32,
            (self.y1 as f64 * sy).round() as i32,
            (self.x2 as f64 * sx).round() as i32,
            (self.y2 as f64 * sy).round() as i32,
        )
    }
}

/// An owned BGR8 image (interleaved), the only pixel format used throughout.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl Frame {
    pub fn new(width: usize, height: usize, data: Vec<u8>) -> Self {
        assert_eq!(data.len(), width * height * 3, "frame buffer size mismatch");
        Frame { width, height, data }
    }

    pub fn zeros(width: usize, height: usize) -> Self {
        Frame { width, height, data: vec![0; width * height * 3] }
    }

    /// A frame of RGBA pixels (`width` x `height`, row by row; the alpha is dropped), as the browser
    /// hands frames over, in the allocation of `buf` (a frame's buffer handed back for reuse).
    /// `rgba` must hold at least `width * height` pixels.
    pub fn from_rgba(width: usize, height: usize, rgba: &[u8], mut buf: Vec<u8>) -> Frame {
        let n = width * height;
        // (a buffer of the right size is written over as it is: every byte of it is set below)
        if buf.len() != n * 3 {
            buf.clear();
            buf.resize(n * 3, 0);
        }
        rgba_to_bgr(&rgba[..n * 4], &mut buf);
        Frame { width, height, data: buf }
    }
}

/// RGBA pixels to BGR (`bgr` holds three bytes per pixel of `rgba`): four pixels at a time by a
/// byte shuffle where the processor has one (SSSE3; SIMD128 in the browser build), what that leaves
/// as 32-bit words, the last pixels one by one. Bytes are only moved, so every way gives the same
/// picture.
pub fn rgba_to_bgr(rgba: &[u8], bgr: &mut [u8]) {
    let n = (rgba.len() / 4).min(bgr.len() / 3);
    let done = shuffle::rgba_to_bgr(&rgba[..n * 4], &mut bgr[..n * 3]);
    rgba_to_bgr_words(&rgba[done * 4..n * 4], &mut bgr[done * 3..n * 3]);
}

/// The byte shuffle of `rgba_to_bgr`: sixteen bytes in, twelve out. A store writes sixteen bytes,
/// the last four of them zeros where the next pixels go: the next store (or `rgba_to_bgr_words`
/// after the last) writes those. Each returns how many pixels it converted, from the start.
#[cfg(target_arch = "x86_64")]
mod shuffle {
    use std::arch::x86_64::*;

    pub fn rgba_to_bgr(rgba: &[u8], bgr: &mut [u8]) -> usize {
        if !is_x86_feature_detected!("ssse3") {
            return 0;
        }
        // SAFETY: the processor has SSSE3 (checked above)
        unsafe { ssse3(rgba, bgr) }
    }

    #[target_feature(enable = "ssse3")]
    unsafe fn ssse3(rgba: &[u8], bgr: &mut [u8]) -> usize {
        let n = (rgba.len() / 4).min(bgr.len() / 3);
        let pick = _mm_setr_epi8(2, 1, 0, 6, 5, 4, 10, 9, 8, 14, 13, 12, -1, -1, -1, -1);
        let mut q = 0;
        while (q + 1) * 4 <= n && q * 12 + 16 <= bgr.len() {
            // SAFETY: sixteen bytes are read inside `rgba` (four whole pixels) and sixteen written
            // inside `bgr` (both checked by the loop's condition)
            let v = _mm_loadu_si128(rgba.as_ptr().add(q * 16) as *const __m128i);
            _mm_storeu_si128(bgr.as_mut_ptr().add(q * 12) as *mut __m128i, _mm_shuffle_epi8(v, pick));
            q += 1;
        }
        q * 4
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
mod shuffle {
    use std::arch::wasm32::*;

    pub fn rgba_to_bgr(rgba: &[u8], bgr: &mut [u8]) -> usize {
        let n = (rgba.len() / 4).min(bgr.len() / 3);
        // (an index past the vector gives 0)
        let pick = i8x16(2, 1, 0, 6, 5, 4, 10, 9, 8, 14, 13, 12, 16, 16, 16, 16);
        let mut q = 0;
        while (q + 1) * 4 <= n && q * 12 + 16 <= bgr.len() {
            // SAFETY: sixteen bytes are read inside `rgba` (four whole pixels) and sixteen written
            // inside `bgr` (both checked by the loop's condition)
            unsafe {
                let v = v128_load(rgba.as_ptr().add(q * 16) as *const v128);
                v128_store(bgr.as_mut_ptr().add(q * 12) as *mut v128, i8x16_swizzle(v, pick));
            }
            q += 1;
        }
        q * 4
    }
}

#[cfg(not(any(target_arch = "x86_64", all(target_arch = "wasm32", target_feature = "simd128"))))]
mod shuffle {
    pub fn rgba_to_bgr(_rgba: &[u8], _bgr: &mut [u8]) -> usize {
        0
    }
}

/// `rgba_to_bgr` without the byte shuffle: four pixels at a time as 32-bit words (twelve bytes out
/// of sixteen), the rest one by one.
fn rgba_to_bgr_words(rgba: &[u8], bgr: &mut [u8]) {
    let n = (rgba.len() / 4).min(bgr.len() / 3);
    let quads = n / 4;
    for (o, p) in bgr[..quads * 12].chunks_exact_mut(12).zip(rgba[..quads * 16].chunks_exact(16)) {
        // a pixel as a little-endian word: R | G << 8 | B << 16 | A << 24, to B | G << 8 | R << 16
        let px = |k: usize| {
            let v = u32::from_le_bytes([p[4 * k], p[4 * k + 1], p[4 * k + 2], p[4 * k + 3]]);
            ((v >> 16) & 0xff) | (v & 0xff00) | ((v & 0xff) << 16)
        };
        let (a, b, c, d) = (px(0), px(1), px(2), px(3));
        o[0..4].copy_from_slice(&(a | (b << 24)).to_le_bytes());
        o[4..8].copy_from_slice(&((b >> 8) | (c << 16)).to_le_bytes());
        o[8..12].copy_from_slice(&((c >> 16) | (d << 8)).to_le_bytes());
    }
    for i in quads * 4..n {
        bgr[i * 3] = rgba[i * 4 + 2];
        bgr[i * 3 + 1] = rgba[i * 4 + 1];
        bgr[i * 3 + 2] = rgba[i * 4];
    }
}

impl Frame {

    #[inline]
    pub fn px(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.width + x) * 3;
        [self.data[i], self.data[i + 1], self.data[i + 2]]
    }

    #[inline]
    pub fn set_px(&mut self, x: usize, y: usize, p: [u8; 3]) {
        let i = (y * self.width + x) * 3;
        self.data[i..i + 3].copy_from_slice(&p);
    }

    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// Crop a rectangle (clamped to the frame). Returns an empty frame if nothing is left.
    pub fn crop(&self, r: Rect) -> Frame {
        let x1 = r.x1.clamp(0, self.width as i32) as usize;
        let x2 = r.x2.clamp(0, self.width as i32) as usize;
        let y1 = r.y1.clamp(0, self.height as i32) as usize;
        let y2 = r.y2.clamp(0, self.height as i32) as usize;
        if x2 <= x1 || y2 <= y1 {
            return Frame::zeros(0, 0);
        }
        let w = x2 - x1;
        let h = y2 - y1;
        let mut data = Vec::with_capacity(w * h * 3);
        for y in y1..y2 {
            let s = (y * self.width + x1) * 3;
            data.extend_from_slice(&self.data[s..s + w * 3]);
        }
        Frame { width: w, height: h, data }
    }

    /// Nearest-neighbour / area resize (bilinear for upscaling).
    pub fn resize(&self, nw: usize, nh: usize) -> Frame {
        if self.is_empty() || nw == 0 || nh == 0 {
            return Frame::zeros(nw, nh);
        }
        let mut out = vec![0u8; nw * nh * 3];
        let sx = self.width as f64 / nw as f64;
        let sy = self.height as f64 / nh as f64;
        if sx >= 1.0 && sy >= 1.0 {
            // box filter when shrinking
            for oy in 0..nh {
                let y0 = (oy as f64 * sy) as usize;
                let y1 = (((oy + 1) as f64 * sy) as usize).clamp(y0 + 1, self.height);
                for ox in 0..nw {
                    let x0 = (ox as f64 * sx) as usize;
                    let x1 = (((ox + 1) as f64 * sx) as usize).clamp(x0 + 1, self.width);
                    let mut acc = [0u32; 3];
                    let mut n = 0u32;
                    for y in y0..y1 {
                        for x in x0..x1 {
                            let p = self.px(x, y);
                            acc[0] += p[0] as u32;
                            acc[1] += p[1] as u32;
                            acc[2] += p[2] as u32;
                            n += 1;
                        }
                    }
                    let i = (oy * nw + ox) * 3;
                    out[i] = (acc[0] / n) as u8;
                    out[i + 1] = (acc[1] / n) as u8;
                    out[i + 2] = (acc[2] / n) as u8;
                }
            }
        } else {
            // bilinear when enlarging (or mixed)
            for oy in 0..nh {
                let fy = ((oy as f64 + 0.5) * sy - 0.5).max(0.0);
                let y0 = fy.floor() as usize;
                let y1 = (y0 + 1).min(self.height - 1);
                let wy = fy - y0 as f64;
                for ox in 0..nw {
                    let fx = ((ox as f64 + 0.5) * sx - 0.5).max(0.0);
                    let x0 = fx.floor() as usize;
                    let x1 = (x0 + 1).min(self.width - 1);
                    let wx = fx - x0 as f64;
                    let p00 = self.px(x0, y0);
                    let p10 = self.px(x1, y0);
                    let p01 = self.px(x0, y1);
                    let p11 = self.px(x1, y1);
                    let i = (oy * nw + ox) * 3;
                    for c in 0..3 {
                        let top = p00[c] as f64 * (1.0 - wx) + p10[c] as f64 * wx;
                        let bot = p01[c] as f64 * (1.0 - wx) + p11[c] as f64 * wx;
                        out[i + c] = (top * (1.0 - wy) + bot * wy).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
        Frame { width: nw, height: nh, data: out }
    }

    pub fn scale(&self, factor: f64) -> Frame {
        self.resize(
            ((self.width as f64) * factor).round().max(1.0) as usize,
            ((self.height as f64) * factor).round().max(1.0) as usize,
        )
    }

    /// Luma (BT.601) per pixel.
    pub fn gray(&self) -> Vec<u8> {
        self.data
            .chunks_exact(3)
            .map(|p| ((p[2] as u32 * 299 + p[1] as u32 * 587 + p[0] as u32 * 114) / 1000) as u8)
            .collect()
    }

    /// OpenCV-compatible HSV (H in 0..180, S and V in 0..255) per pixel.
    pub fn hsv(&self) -> Vec<[u8; 3]> {
        self.data.chunks_exact(3).map(|p| bgr_to_hsv([p[0], p[1], p[2]])).collect()
    }
}

/// Whiteness of a pixel, as the HUD's templates are made: bright and unsaturated, min(B,G,R) -
/// 0.6 (max - min), at least 0 (white text and outlines bright; colours and darks low).
pub fn whiteness(p: [u8; 3]) -> f32 {
    let mn = p[0].min(p[1]).min(p[2]) as f32;
    let mx = p[0].max(p[1]).max(p[2]) as f32;
    (mn - 0.6 * (mx - mn)).max(0.0)
}

/// OpenCV convention: H ∈ [0,180), S,V ∈ [0,255].
pub fn bgr_to_hsv(p: [u8; 3]) -> [u8; 3] {
    let (b, g, r) = (p[0] as f32, p[1] as f32, p[2] as f32);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let v = max;
    let delta = max - min;
    let s = if max > 0.0 { 255.0 * delta / max } else { 0.0 };
    let mut h = if delta <= 0.0 {
        0.0
    } else if max == r {
        60.0 * (g - b) / delta
    } else if max == g {
        120.0 + 60.0 * (b - r) / delta
    } else {
        240.0 + 60.0 * (r - g) / delta
    };
    if h < 0.0 {
        h += 360.0;
    }
    [(h / 2.0).round().min(179.0) as u8, s.round().min(255.0) as u8, v.round().min(255.0) as u8]
}

/// Fraction of pixels whose luma is below `th`.
pub fn dark_frac(f: &Frame, th: u8) -> f64 {
    if f.is_empty() {
        return 0.0;
    }
    let g = f.gray();
    g.iter().filter(|&&v| v < th).count() as f64 / g.len() as f64
}

/// Fraction of pixels whose luma is above `th`.
pub fn bright_frac(f: &Frame, th: u8) -> f64 {
    if f.is_empty() {
        return 0.0;
    }
    let g = f.gray();
    g.iter().filter(|&&v| v > th).count() as f64 / g.len() as f64
}

/// Fraction of pixels for which `pred(h, s, v)` holds.
pub fn hsv_frac(f: &Frame, pred: impl Fn(u8, u8, u8) -> bool) -> f64 {
    if f.is_empty() {
        return 0.0;
    }
    let n = f.width * f.height;
    let hit = f.data.chunks_exact(3).filter(|p| {
        let [h, s, v] = bgr_to_hsv([p[0], p[1], p[2]]);
        pred(h, s, v)
    }).count();
    hit as f64 / n as f64
}

/// Load a PNG/JPEG into a BGR frame; returns the alpha channel separately when present.
pub fn load_image(path: &std::path::Path) -> anyhow::Result<(Frame, Option<Vec<u8>>)> {
    let bytes = std::fs::read(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    decode_image(&bytes)
}

/// A PNG/JPEG file's bytes as a BGR frame and (when present) its alpha channel.
pub fn decode_image(bytes: &[u8]) -> anyhow::Result<(Frame, Option<Vec<u8>>)> {
    let img = image::load_from_memory(bytes)?;
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width() as usize, rgba.height() as usize);
    let mut data = Vec::with_capacity(w * h * 3);
    let mut alpha = Vec::with_capacity(w * h);
    let mut has_alpha = false;
    for p in rgba.pixels() {
        data.extend_from_slice(&[p[2], p[1], p[0]]);
        alpha.push(p[3]);
        if p[3] != 255 {
            has_alpha = true;
        }
    }
    Ok((Frame { width: w, height: h, data }, if has_alpha { Some(alpha) } else { None }))
}

/// Save a BGR frame as PNG (debugging / calibration output).
pub fn save_png(f: &Frame, path: &std::path::Path) -> anyhow::Result<()> {
    let mut rgb = Vec::with_capacity(f.data.len());
    for p in f.data.chunks_exact(3) {
        rgb.extend_from_slice(&[p[2], p[1], p[0]]);
    }
    let img = image::RgbImage::from_raw(f.width as u32, f.height as u32, rgb)
        .ok_or_else(|| anyhow::anyhow!("bad frame size"))?;
    img.save(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RGBA to BGR, by the shuffle, by words and the rest: every byte where the plain loop puts it,
    /// and nothing written past the picture.
    #[test]
    fn rgba_converts_like_the_plain_loop() {
        for n in (0usize..40).chain([63, 64, 65, 1280 * 3 + 2, 1280 * 720]) {
            let rgba: Vec<u8> = (0..n * 4).map(|i| (i * 131 % 251) as u8).collect();
            let mut plain = Vec::new();
            for p in rgba.chunks_exact(4) {
                plain.extend_from_slice(&[p[2], p[1], p[0]]);
            }
            let f = Frame::from_rgba(n, 1, &rgba, vec![7; 5]);
            assert_eq!(f.data, plain, "{n} pixels");
            // the words alone (what a processor without the shuffle runs)
            let mut words = vec![9u8; n * 3];
            rgba_to_bgr_words(&rgba, &mut words);
            assert_eq!(words, plain, "{n} pixels as words");
            // a longer output keeps what is behind the picture
            let mut long = vec![5u8; n * 3 + 7];
            rgba_to_bgr(&rgba, &mut long[..n * 3]);
            assert_eq!(&long[..n * 3], &plain[..], "{n} pixels in a longer buffer");
            assert!(long[n * 3..].iter().all(|&b| b == 5), "{n} pixels: bytes behind the picture changed");
        }
    }

    #[test]
    fn hsv_matches_opencv_convention() {
        assert_eq!(bgr_to_hsv([0, 0, 255]), [0, 255, 255]); // pure red
        assert_eq!(bgr_to_hsv([0, 255, 0]), [60, 255, 255]); // pure green
        assert_eq!(bgr_to_hsv([255, 0, 0]), [120, 255, 255]); // pure blue
        assert_eq!(bgr_to_hsv([200, 200, 200]), [0, 0, 200]); // grey
    }

    #[test]
    fn crop_and_fractions() {
        let mut f = Frame::zeros(10, 10);
        for x in 0..5 {
            for y in 0..10 {
                f.set_px(x, y, [255, 255, 255]);
            }
        }
        let c = f.crop(Rect::new(0, 0, 5, 10));
        assert_eq!((c.width, c.height), (5, 10));
        assert!((bright_frac(&c, 200) - 1.0).abs() < 1e-9);
        assert!((dark_frac(&f, 60) - 0.5).abs() < 1e-9);
        assert!(f.crop(Rect::new(20, 20, 30, 30)).is_empty());
    }
}

/// Draw a one-pixel rectangle outline (debug overlays).
pub fn draw_rect(f: &mut Frame, r: Rect, color: [u8; 3]) {
    if f.width == 0 || f.height == 0 {
        return;
    }
    let (w, h) = (f.width as i32, f.height as i32);
    let x1 = r.x1.clamp(0, w - 1);
    let x2 = r.x2.clamp(0, w - 1);
    let y1 = r.y1.clamp(0, h - 1);
    let y2 = r.y2.clamp(0, h - 1);
    for x in x1..=x2 {
        f.set_px(x as usize, y1 as usize, color);
        f.set_px(x as usize, y2 as usize, color);
    }
    for y in y1..=y2 {
        f.set_px(x1 as usize, y as usize, color);
        f.set_px(x2 as usize, y as usize, color);
    }
}
