//! Image decoding with limits, so a huge or deliberately malformed file can't exhaust memory.
//!
//! - Files over `MAX_FILE_BYTES` and images over `MAX_PIXELS` are refused before decoding.
//! - Each decode reserves its estimated memory from a shared budget (`MEMORY_BUDGET`), so the
//!   worker threads together never go over it: a big photo waits for the others to finish.
//! - The decoders themselves are capped too (`max_alloc`, `set_max_decoding_buffer_size`).
//!
//! JPEG photos are decoded already downscaled (scaling in the DCT), which is what makes a 12 MP
//! photo take milliseconds instead of half a second.
use image::{DynamicImage, GenericImageView, ImageReader, Limits};
use std::fs;
use std::io::Cursor;
use std::path::Path;
use std::sync::{Condvar, Mutex};

const MB: u64 = 1024 * 1024;
pub const MAX_FILE_BYTES: u64 = 300 * MB;
pub const MAX_PIXELS: u64 = 200_000_000;
const MAX_SIDE: u32 = 60_000;
const MAX_DECODE_BYTES: u64 = 1024 * MB;
const MEMORY_BUDGET: u64 = 1536 * MB;

#[derive(Clone, Copy)]
pub enum Fit {
    /// the short side is N (thumbnails)
    Outside(u32),
    /// the long side is at most N (phone view)
    Inside(u32),
}

impl Fit {
    fn scale(self, w: u32, h: u32) -> f64 {
        let s = match self {
            Fit::Outside(n) => n as f64 / w.min(h).max(1) as f64,
            Fit::Inside(n) => n as f64 / w.max(h).max(1) as f64,
        };
        s.min(1.0)
    }
}

// ------------------------------------------------------------------ memory budget

struct Budget {
    used: Mutex<u64>,
    freed: Condvar,
}

static BUDGET: Budget = Budget { used: Mutex::new(0), freed: Condvar::new() };

/// Memory reserved for one decode; given back when dropped.
struct Reservation(u64);

fn reserve(bytes: u64) -> Reservation {
    let bytes = bytes.min(MEMORY_BUDGET);
    let mut used = BUDGET.used.lock().unwrap_or_else(|e| e.into_inner());
    // wait while others hold the memory (alone, any decode within the limits may go ahead)
    while *used > 0 && *used + bytes > MEMORY_BUDGET {
        used = BUDGET.freed.wait(used).unwrap_or_else(|e| e.into_inner());
    }
    *used += bytes;
    Reservation(bytes)
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut used = BUDGET.used.lock().unwrap_or_else(|e| e.into_inner());
        *used -= self.0;
        BUDGET.freed.notify_all();
    }
}

fn check_size(w: u32, h: u32) -> Result<(), String> {
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || w as u64 * h as u64 > MAX_PIXELS {
        return Err(format!("imagen demasiado grande ({w} × {h})"));
    }
    Ok(())
}

// ------------------------------------------------------------------ decoding

fn exif_orientation(bytes: &[u8]) -> u32 {
    exif::Reader::new()
        .read_from_container(&mut Cursor::new(bytes))
        .ok()
        .and_then(|e| e.get_field(exif::Tag::Orientation, exif::In::PRIMARY).and_then(|f| f.value.get_uint(0)))
        .unwrap_or(1)
}

/// A JPEG decoded straight to a reduced size (1/2, 1/4 or 1/8). None: use the general decoder.
fn decode_jpeg_scaled(bytes: &[u8], fit: Fit) -> Result<Option<DynamicImage>, String> {
    let mut d = jpeg_decoder::Decoder::new(Cursor::new(bytes));
    if d.read_info().is_err() {
        return Ok(None);
    }
    let Some(info) = d.info() else { return Ok(None) };
    let (w, h) = (info.width as u32, info.height as u32);
    check_size(w, h)?;
    d.set_max_decoding_buffer_size(MAX_DECODE_BYTES as usize);
    let s = fit.scale(w, h);
    let (rw, rh) = (((w as f64) * s).ceil() as u16, ((h as f64) * s).ceil() as u16);
    let Ok((sw, sh)) = d.scale(rw.max(1), rh.max(1)) else { return Ok(None) };
    // progressive JPEGs keep every coefficient of the full image while decoding
    let _mem = reserve(w as u64 * h as u64 * 2 * 3 + sw as u64 * sh as u64 * 3);
    let Ok(px) = d.decode() else { return Ok(None) };
    let Some(info) = d.info() else { return Ok(None) };
    let (sw, sh) = (sw as u32, sh as u32);
    Ok(match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => image::RgbImage::from_raw(sw, sh, px).map(DynamicImage::ImageRgb8),
        jpeg_decoder::PixelFormat::L8 => image::GrayImage::from_raw(sw, sh, px).map(DynamicImage::ImageLuma8),
        _ => None, // CMYK and other rare formats: the general decoder
    })
}

fn decode_general(bytes: &[u8]) -> Result<DynamicImage, String> {
    let reader = || ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string());
    let (w, h) = reader()?.into_dimensions().map_err(|e| e.to_string())?;
    check_size(w, h)?;
    // the decoded image plus room for the decoder's own buffers (16-bit and alpha formats)
    let _mem = reserve(w as u64 * h as u64 * 8);
    let mut r = reader()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    r.limits(limits);
    r.decode().map_err(|e| e.to_string())
}

pub fn decode(path: &Path, fit: Fit) -> Result<DynamicImage, String> {
    let len = fs::metadata(path).map_err(|e| e.to_string())?.len();
    if len > MAX_FILE_BYTES {
        return Err(format!("archivo demasiado grande ({} MB)", len / MB));
    }
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let orientation = exif_orientation(&bytes);
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let fast = if ext == "jpg" || ext == "jpeg" { decode_jpeg_scaled(&bytes, fit)? } else { None };
    let img = match fast {
        Some(i) => i,
        None => decode_general(&bytes)?,
    };
    // rotate according to the EXIF tag
    Ok(apply_orientation(fit_to(img, fit), orientation))
}

fn apply_orientation(img: DynamicImage, orientation: u32) -> DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

/// Scales an image down (never up) to fit.
pub fn fit_to(img: DynamicImage, fit: Fit) -> DynamicImage {
    let (w, h) = img.dimensions();
    let s = fit.scale(w, h);
    if s >= 1.0 {
        return img;
    }
    let (nw, nh) = (((w as f64) * s).round().max(1.0) as u32, ((h as f64) * s).round().max(1.0) as u32);
    img.thumbnail_exact(nw, nh)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bmp(w: i32, h: i32) -> Vec<u8> {
        let mut out = Vec::new();
        image::RgbImage::new(2, 2).write_to(&mut Cursor::new(&mut out), image::ImageFormat::Bmp).unwrap();
        // forge the size in the header: the file claims to be enormous
        out[18..22].copy_from_slice(&w.to_le_bytes());
        out[22..26].copy_from_slice(&h.to_le_bytes());
        out
    }

    #[test]
    fn refuses_images_claiming_huge_sizes() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("bomb.bmp");
        std::fs::write(&p, bmp(50_000, 50_000)).unwrap();
        let t = std::time::Instant::now();
        let e = decode(&p, Fit::Outside(360)).unwrap_err();
        assert!(e.contains("demasiado grande"), "{e}");
        assert!(t.elapsed().as_millis() < 500, "refused before decoding");
    }

    #[test]
    fn decodes_normal_images() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("ok.png");
        image::RgbImage::from_pixel(800, 400, image::Rgb([200, 10, 10])).save(&p).unwrap();
        let img = decode(&p, Fit::Outside(360)).unwrap();
        assert_eq!(img.dimensions(), (720, 360));
        let img = decode(&p, Fit::Inside(200)).unwrap();
        assert_eq!(img.dimensions(), (200, 100));
    }

    #[test]
    fn budget_is_given_back() {
        // each reservation takes the whole budget: if one were not given back, the next would wait forever
        for _ in 0..3 {
            let _r = reserve(MEMORY_BUDGET);
        }
    }
}
