//! `Thumbnailer`: thumbnails (short side 360 px, uncropped) and 2048 px versions for phones,
//! made by a few worker threads and cached on disk.
//!
//! Requests are served newest first (what is on screen); a request the browser gave up on
//! (the photo scrolled away) is skipped. When idle, thumbnails are made in the background.
mod decode;
pub mod video;

use crate::domain::model::Item;
use crate::ports::{BoxFuture, Thumbnailer};
use decode::{decode, Fit};
use image::DynamicImage;
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

pub const THUMB_SIZE: u32 = 360;
pub const PREVIEW_SIZE: u32 = 2048;
const WORKERS: usize = 3;
/// 2048 px versions made at the same time (each one holds a whole photo in memory)
const PREVIEWS: usize = 2;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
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
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut w, quality).encode_image(&img.to_rgb8()).map_err(|e| e.to_string())
    })();
    if let Err(e) = res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    fs::rename(&tmp, out).map_err(|e| e.to_string())
}

struct Job {
    item: Arc<Item>,
    cancelled: Arc<AtomicBool>,
    tx: oneshot::Sender<Result<PathBuf, String>>,
}

struct Background {
    pending: VecDeque<Arc<Item>>,
    start_after: Instant,
    total: usize,
}

struct Inner {
    thumb_dir: PathBuf,
    preview_dir: PathBuf,
    ffmpeg: Option<PathBuf>,
    queue: Mutex<Vec<Job>>, // LIFO: the latest request is what is on screen
    cv: Condvar,
    running: AtomicUsize,
    bg: Mutex<Background>,
    bg_done: AtomicUsize,
    previews: tokio::sync::Semaphore,
}

#[derive(Clone)]
pub struct Thumbs(Arc<Inner>);

/// If the request future is dropped (the browser cancelled it), the job is marked as cancelled.
struct CancelGuard(Arc<AtomicBool>, bool);
impl Drop for CancelGuard {
    fn drop(&mut self) {
        if !self.1 {
            self.0.store(true, Ordering::Relaxed);
        }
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
            bg: Mutex::new(Background { pending: VecDeque::new(), start_after: Instant::now(), total: 0 }),
            bg_done: AtomicUsize::new(0),
            previews: tokio::sync::Semaphore::new(PREVIEWS),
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

    fn thumb_path(&self, it: &Item) -> PathBuf {
        Self::path_in(&self.0.thumb_dir, &it.thumb_key)
    }

    fn build_thumb(&self, it: &Item) -> Result<PathBuf, String> {
        let out = self.thumb_path(it);
        if out.exists() {
            return Ok(out);
        }
        if it.is_video {
            video::make_video_thumb(self.0.ffmpeg.as_deref(), &it.full, &out, THUMB_SIZE)?;
        } else {
            let img = decode(&it.full, Fit::Outside(THUMB_SIZE))?;
            write_jpeg(&img, &out, 74)?;
        }
        Ok(out)
    }

    fn worker(&self, does_background: bool) {
        loop {
            let job = {
                let mut q = lock(&self.0.queue);
                loop {
                    if let Some(j) = q.pop() {
                        break Some(j);
                    }
                    let (g, to) = self.0.cv.wait_timeout(q, Duration::from_millis(1500)).unwrap_or_else(|e| e.into_inner());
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
                    // a panic in a decoder must not take the worker down with it
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.build_thumb(&j.item)))
                        .unwrap_or_else(|_| Err("decoder failure".into()));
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
            if !lock(&self.0.queue).is_empty() || self.0.running.load(Ordering::Relaxed) > 0 {
                return;
            }
            let next = {
                let mut bg = lock(&self.0.bg);
                if Instant::now() < bg.start_after {
                    return;
                }
                bg.pending.pop_front()
            };
            let Some(it) = next else { return };
            if self.thumb_path(&it).exists() {
                continue;
            }
            let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.build_thumb(&it))).map(|r| r.is_ok()).unwrap_or(false);
            if ok {
                self.0.bg_done.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

impl Thumbnailer for Thumbs {
    fn thumbnail(&self, it: Arc<Item>) -> BoxFuture<Result<PathBuf, String>> {
        let me = self.clone();
        Box::pin(async move {
            let out = me.thumb_path(&it);
            if out.exists() {
                return Ok(out);
            }
            let cancelled = Arc::new(AtomicBool::new(false));
            let mut guard = CancelGuard(cancelled.clone(), false);
            let (tx, rx) = oneshot::channel();
            lock(&me.0.queue).push(Job { item: it, cancelled, tx });
            me.0.cv.notify_one();
            let r = rx.await.map_err(|_| "cancelled".to_string())?;
            guard.1 = true;
            r
        })
    }

    fn preview(&self, it: Arc<Item>) -> BoxFuture<Result<PathBuf, String>> {
        let out = Self::path_in(&self.0.preview_dir, &it.thumb_key);
        let me = self.clone();
        Box::pin(async move {
            if out.exists() {
                return Ok(out);
            }
            // a request that is given up on while waiting here never starts
            let _turn = me.0.previews.acquire().await.map_err(|e| e.to_string())?;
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
        })
    }

    fn prefetch(&self, list: Vec<Arc<Item>>) {
        let mut bg = lock(&self.0.bg);
        bg.total = list.len();
        bg.pending = list.into();
        bg.start_after = Instant::now() + Duration::from_secs(8);
    }

    fn status(&self) -> serde_json::Value {
        let bg = lock(&self.0.bg);
        serde_json::json!({
            "thumbsQueue": lock(&self.0.queue).len(),
            "running": self.0.running.load(Ordering::Relaxed),
            "background": { "done": self.0.bg_done.load(Ordering::Relaxed), "pending": bg.pending.len(), "total": bg.total }
        })
    }
}
