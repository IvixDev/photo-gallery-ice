//! Thumbnails (short side 360 px, uncropped) and 2048 px versions for phones.
//!
//! JPEG photos are decoded already downscaled (scaling in the DCT, as sharp did), which is
//! what makes a 12 MP photo take milliseconds instead of half a second.
//!
//! Video thumbnails come from FFmpeg when it is installed, and otherwise from Windows itself
//! (the same thumbnails File Explorer shows), so they work out of the box.
use crate::library::Item;
use image::{DynamicImage, GenericImageView, ImageReader};
use std::collections::VecDeque;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

pub const THUMB_SIZE: u32 = 360;
pub const PREVIEW_SIZE: u32 = 2048;
const WORKERS: usize = 3;

#[derive(Clone, Copy)]
enum Fit {
    /// the short side is N (thumbnails)
    Outside(u32),
    /// the long side is at most N (phone view)
    Inside(u32),
}

impl Fit {
    fn scale(self, w: u32, h: u32) -> f64 {
        let s = match self {
            Fit::Outside(n) => n as f64 / w.min(h) as f64,
            Fit::Inside(n) => n as f64 / w.max(h) as f64,
        };
        s.min(1.0)
    }
}

fn exif_orientation(bytes: &[u8]) -> u32 {
    exif::Reader::new()
        .read_from_container(&mut Cursor::new(bytes))
        .ok()
        .and_then(|e| e.get_field(exif::Tag::Orientation, exif::In::PRIMARY).and_then(|f| f.value.get_uint(0)))
        .unwrap_or(1)
}

/// A JPEG decoded straight to a reduced size (1/2, 1/4 or 1/8).
fn decode_jpeg_scaled(bytes: &[u8], fit: Fit) -> Option<DynamicImage> {
    let mut d = jpeg_decoder::Decoder::new(Cursor::new(bytes));
    d.read_info().ok()?;
    let info = d.info()?;
    let (w, h) = (info.width as u32, info.height as u32);
    let s = fit.scale(w, h);
    let (rw, rh) = (((w as f64) * s).ceil() as u16, ((h as f64) * s).ceil() as u16);
    let (sw, sh) = d.scale(rw.max(1), rh.max(1)).ok()?;
    let px = d.decode().ok()?;
    let info = d.info()?;
    let (sw, sh) = (sw as u32, sh as u32);
    match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => image::RgbImage::from_raw(sw, sh, px).map(DynamicImage::ImageRgb8),
        jpeg_decoder::PixelFormat::L8 => image::GrayImage::from_raw(sw, sh, px).map(DynamicImage::ImageLuma8),
        _ => None, // CMYK and other rare formats: use the general decoder
    }
}

fn decode(path: &Path, fit: Fit) -> Result<DynamicImage, String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let orientation = exif_orientation(&bytes);
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut img = if ext == "jpg" || ext == "jpeg" { decode_jpeg_scaled(&bytes, fit) } else { None };
    if img.is_none() {
        let mut r = ImageReader::new(Cursor::new(&bytes)).with_guessed_format().map_err(|e| e.to_string())?;
        r.no_limits();
        img = Some(r.decode().map_err(|e| e.to_string())?);
    }
    let img = fit_to(img.unwrap(), fit);
    // rotate according to the EXIF tag (as sharp did with .rotate())
    Ok(apply_orientation(img, orientation))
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
fn fit_to(img: DynamicImage, fit: Fit) -> DynamicImage {
    let (w, h) = img.dimensions();
    let s = fit.scale(w, h);
    if s >= 1.0 {
        return img;
    }
    let (nw, nh) = (((w as f64) * s).round().max(1.0) as u32, ((h as f64) * s).round().max(1.0) as u32);
    img.thumbnail_exact(nw, nh)
}

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn tmp_for(out: &Path) -> PathBuf {
    let n = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    out.with_extension(format!("tmp{}-{n}.jpg", std::process::id()))
}

fn write_jpeg(img: &DynamicImage, out: &Path, quality: u8) -> Result<(), String> {
    if let Some(p) = out.parent() {
        fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    let tmp = tmp_for(out);
    let res = (|| {
        let f = fs::File::create(&tmp).map_err(|e| e.to_string())?;
        let mut w = std::io::BufWriter::new(f);
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut w, quality)
            .encode_image(&img.to_rgb8())
            .map_err(|e| e.to_string())
    })();
    if let Err(e) = res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    fs::rename(&tmp, out).map_err(|e| e.to_string())
}

fn run_ffmpeg(ffmpeg: &Path, args: &[&std::ffi::OsStr]) -> bool {
    use wait_timeout::ChildExt;
    let mut cmd = Command::new(ffmpeg);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let Ok(mut child) = cmd.spawn() else { return false };
    match child.wait_timeout(Duration::from_secs(30)) {
        Ok(Some(st)) => st.success(),
        _ => {
            let _ = child.kill();
            false
        }
    }
}

/// A frame of the video: with FFmpeg if there is one, otherwise with Windows.
fn make_video_thumb(ffmpeg: Option<&Path>, src: &Path, out: &Path) -> Result<(), String> {
    let by_ffmpeg = match ffmpeg {
        Some(f) => ffmpeg_thumb(f, src, out),
        None => Err("ffmpeg not available".into()),
    };
    by_ffmpeg.or_else(|e| match shell::thumbnail(src, THUMB_SIZE * 2) {
        Ok(img) => write_jpeg(&fit_to(img, Fit::Outside(THUMB_SIZE)), out, 74),
        Err(e2) => Err(format!("{e}; Windows: {e2}")),
    })
}

fn ffmpeg_thumb(ffmpeg: &Path, src: &Path, out: &Path) -> Result<(), String> {
    if let Some(p) = out.parent() {
        fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    let vf = format!("scale={THUMB_SIZE}:{THUMB_SIZE}:force_original_aspect_ratio=increase");
    for ss in ["1", "0"] {
        let tmp = tmp_for(out);
        let args: Vec<&std::ffi::OsStr> = vec![
            "-v".as_ref(), "error".as_ref(), "-y".as_ref(), "-ss".as_ref(), ss.as_ref(), "-i".as_ref(), src.as_os_str(),
            "-frames:v".as_ref(), "1".as_ref(), "-vf".as_ref(), vf.as_ref(), "-q:v".as_ref(), "5".as_ref(), tmp.as_os_str(),
        ];
        if run_ffmpeg(ffmpeg, &args) && fs::metadata(&tmp).map(|m| m.len() > 0).unwrap_or(false) {
            return fs::rename(&tmp, out).map_err(|e| e.to_string());
        }
        let _ = fs::remove_file(&tmp);
    }
    Err("could not extract a frame".into())
}

/// Thumbnails from the Windows Shell (IShellItemImageFactory): uses the codecs installed in
/// Windows, so MP4/MOV/AVI/WMV… get a picture without any extra download.
#[cfg(windows)]
mod shell {
    use image::{DynamicImage, RgbImage};
    use std::ffi::c_void;
    use std::path::Path;
    use windows::core::HSTRING;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS, HGDIOBJ,
    };
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_THUMBNAILONLY};

    pub fn thumbnail(path: &Path, size: u32) -> Result<DynamicImage, String> {
        unsafe {
            // once per thread; "already initialised" is fine too
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let factory: IShellItemImageFactory =
                SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None).map_err(|e| e.message())?;
            let side = size as i32;
            // THUMBNAILONLY: a real frame or nothing, never the file type icon
            let hbmp = factory
                .GetImage(SIZE { cx: side, cy: side }, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK)
                .map_err(|e| e.message())?;
            let obj = HGDIOBJ(hbmp.0);
            let mut bm = BITMAP::default();
            let ok = GetObjectW(obj, std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut c_void));
            let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
            if ok == 0 || w <= 0 || h <= 0 {
                let _ = DeleteObject(obj);
                return Err("empty thumbnail".into());
            }
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down rows
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bgra = vec![0u8; (w * h * 4) as usize];
            let dc = CreateCompatibleDC(None);
            let lines = GetDIBits(dc, hbmp, 0, h as u32, Some(bgra.as_mut_ptr() as *mut c_void), &mut info, DIB_RGB_COLORS);
            let _ = DeleteDC(dc);
            let _ = DeleteObject(obj);
            if lines == 0 {
                return Err("could not read the thumbnail".into());
            }
            // BGRA (alpha already premultiplied, i.e. over black) → RGB
            let rgb: Vec<u8> = bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
            RgbImage::from_raw(w as u32, h as u32, rgb).map(DynamicImage::ImageRgb8).ok_or_else(|| "bad bitmap".into())
        }
    }
}

#[cfg(not(windows))]
mod shell {
    pub fn thumbnail(_: &std::path::Path, _: u32) -> Result<image::DynamicImage, String> {
        Err("only available on Windows".into())
    }
}

// ------------------------------------------------------------------ job queue

struct Job {
    item: Arc<Item>,
    cancelled: Arc<AtomicBool>,
    tx: oneshot::Sender<Result<PathBuf, String>>,
}

struct Inner {
    thumb_dir: PathBuf,
    preview_dir: PathBuf,
    ffmpeg: Option<PathBuf>,
    queue: Mutex<Vec<Job>>, // LIFO: the latest request is what is on screen
    cv: Condvar,
    running: AtomicUsize,
    bg: Mutex<(VecDeque<Arc<Item>>, Instant, usize)>, // (pending, start after, total)
    bg_done: AtomicUsize,
}

#[derive(Clone)]
pub struct Thumbs(Arc<Inner>);

/// If the browser cancels the request (the photo scrolled off screen), the job is marked as cancelled.
pub struct CancelGuard(Arc<AtomicBool>, bool);
impl Drop for CancelGuard {
    fn drop(&mut self) {
        if !self.1 {
            self.0.store(true, Ordering::Relaxed);
        }
    }
}
impl CancelGuard {
    pub fn done(mut self) {
        self.1 = true;
    }
}

impl Thumbs {
    pub fn new(data_dir: &Path, ffmpeg: Option<PathBuf>) -> Self {
        let thumb_dir = data_dir.join("thumbs2");
        let preview_dir = data_dir.join("previews");
        let _ = fs::create_dir_all(&thumb_dir);
        let _ = fs::create_dir_all(&preview_dir);
        let t = Thumbs(Arc::new(Inner {
            thumb_dir,
            preview_dir,
            ffmpeg,
            queue: Mutex::new(Vec::new()),
            cv: Condvar::new(),
            running: AtomicUsize::new(0),
            bg: Mutex::new((VecDeque::new(), Instant::now(), 0)),
            bg_done: AtomicUsize::new(0),
        }));
        for n in 0..WORKERS {
            let t2 = t.clone();
            std::thread::Builder::new().name(format!("thumbs-{n}")).spawn(move || t2.worker(n == 0)).ok();
        }
        t
    }

    fn path_in(dir: &Path, key: &str) -> PathBuf {
        dir.join(&key[..2]).join(format!("{key}.jpg"))
    }
    pub fn thumb_path(&self, it: &Item) -> PathBuf {
        Self::path_in(&self.0.thumb_dir, &it.thumb_key)
    }

    fn build_thumb(&self, it: &Item) -> Result<PathBuf, String> {
        let out = self.thumb_path(it);
        if out.exists() {
            return Ok(out);
        }
        if it.is_video {
            make_video_thumb(self.0.ffmpeg.as_deref(), &it.full, &out)?;
        } else {
            let img = decode(&it.full, Fit::Outside(THUMB_SIZE))?;
            write_jpeg(&img, &out, 74)?;
        }
        Ok(out)
    }

    fn worker(&self, does_background: bool) {
        loop {
            let job = {
                let mut q = self.0.queue.lock().unwrap();
                loop {
                    if let Some(j) = q.pop() {
                        break Some(j);
                    }
                    let (g, to) = self.0.cv.wait_timeout(q, Duration::from_millis(1500)).unwrap();
                    q = g;
                    if to.timed_out() && q.is_empty() && does_background {
                        break None;
                    }
                }
            };
            match job {
                Some(j) => {
                    if j.cancelled.load(Ordering::Relaxed) {
                        let _ = j.tx.send(Err("cancelled".into()));
                        continue;
                    }
                    self.0.running.fetch_add(1, Ordering::Relaxed);
                    let r = self.build_thumb(&j.item);
                    self.0.running.fetch_sub(1, Ordering::Relaxed);
                    let _ = j.tx.send(r);
                }
                None => self.background_step(),
            }
        }
    }

    /// Background thumbnails, newest to oldest, only while nothing else is being requested
    /// (so scrolling is smooth next time).
    fn background_step(&self) {
        loop {
            if !self.0.queue.lock().unwrap().is_empty() || self.0.running.load(Ordering::Relaxed) > 0 {
                return;
            }
            let next = {
                let mut bg = self.0.bg.lock().unwrap();
                if Instant::now() < bg.1 {
                    return;
                }
                bg.0.pop_front()
            };
            let Some(it) = next else { return };
            if self.thumb_path(&it).exists() {
                continue;
            }
            if self.build_thumb(&it).is_ok() {
                self.0.bg_done.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    pub fn set_background(&self, list: Vec<Arc<Item>>) {
        let mut bg = self.0.bg.lock().unwrap();
        bg.2 = list.len();
        bg.0 = list.into();
        bg.1 = Instant::now() + Duration::from_secs(8);
    }

    /// Path of the thumbnail, generating it if needed.
    pub async fn get(&self, it: Arc<Item>) -> Result<PathBuf, String> {
        let out = self.thumb_path(&it);
        if out.exists() {
            return Ok(out);
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let guard = CancelGuard(cancelled.clone(), false);
        let (tx, rx) = oneshot::channel();
        self.0.queue.lock().unwrap().push(Job { item: it, cancelled, tx });
        self.0.cv.notify_one();
        let r = rx.await.map_err(|_| "cancelled".to_string())?;
        guard.done();
        r
    }

    /// 2048 px version (for viewing on a phone), kept for next time.
    pub async fn preview(&self, it: Arc<Item>) -> Result<PathBuf, String> {
        let out = Self::path_in(&self.0.preview_dir, &it.thumb_key);
        if out.exists() {
            return Ok(out);
        }
        tokio::task::spawn_blocking(move || {
            let img = decode(&it.full, Fit::Inside(PREVIEW_SIZE))?;
            write_jpeg(&img, &out, 84)?;
            Ok(out)
        })
        .await
        .map_err(|e| e.to_string())?
    }

    pub fn status(&self) -> serde_json::Value {
        let bg = self.0.bg.lock().unwrap();
        serde_json::json!({
            "thumbsQueue": self.0.queue.lock().unwrap().len(),
            "running": self.0.running.load(Ordering::Relaxed),
            "background": { "done": self.0.bg_done.load(Ordering::Relaxed), "pending": bg.0.len(), "total": bg.2 }
        })
    }
}
