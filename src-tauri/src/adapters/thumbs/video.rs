//! A frame for video thumbnails: from FFmpeg when it is installed, otherwise from Windows
//! itself (the same thumbnails File Explorer shows), so they work out of the box.
use super::decode::{fit_to, Fit};
use super::write_jpeg;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// FFmpeg is optional and only taken from the PATH, from absolute folders that are neither the
/// app's own folder nor the current one: an `ffmpeg.exe` that happens to sit next to the app
/// (in Downloads, say) is never run.
pub fn find_ffmpeg(path_var: Option<OsString>, app_dir: &Path, cwd: Option<&Path>) -> Option<PathBuf> {
    let norm = |p: &Path| p.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
    let excluded: Vec<String> = [Some(app_dir), cwd].into_iter().flatten().map(norm).collect();
    std::env::split_paths(&path_var?)
        .filter(|d| d.is_absolute() && !excluded.contains(&norm(d)))
        .map(|d| d.join("ffmpeg.exe"))
        .find(|f| f.is_file())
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

fn ffmpeg_thumb(ffmpeg: &Path, src: &Path, out: &Path, size: u32) -> Result<(), String> {
    if let Some(p) = out.parent() {
        fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    let vf = format!("scale={size}:{size}:force_original_aspect_ratio=increase");
    for ss in ["1", "0"] {
        let tmp = super::tmp_for(out);
        // "-i" is followed by an absolute path, so a file name can never be read as an option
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

pub fn make_video_thumb(ffmpeg: Option<&Path>, src: &Path, out: &Path, size: u32) -> Result<(), String> {
    let by_ffmpeg = match ffmpeg {
        Some(f) if src.is_absolute() => ffmpeg_thumb(f, src, out, size),
        _ => Err("ffmpeg not available".into()),
    };
    by_ffmpeg.or_else(|e| match shell::thumbnail(src, size * 2) {
        Ok(img) => write_jpeg(&fit_to(img, Fit::Outside(size)), out, 74),
        Err(e2) => Err(format!("{e}; Windows: {e2}")),
    })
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
            // a thumbnail is small: anything else is refused rather than allocated
            if ok == 0 || w <= 0 || h <= 0 || w > 4096 || h > 4096 {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffmpeg_next_to_the_app_is_never_used() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Downloads");
        let tools = dir.path().join("tools");
        fs::create_dir_all(&app).unwrap();
        fs::create_dir_all(&tools).unwrap();
        fs::write(app.join("ffmpeg.exe"), b"planted").unwrap();
        // only in the app's folder (even if it is on the PATH): not found
        let path = std::env::join_paths([&app]).unwrap();
        assert_eq!(find_ffmpeg(Some(path), &app, None), None);
        // the current folder and relative PATH entries are ignored too
        let path = std::env::join_paths([PathBuf::from("."), app.clone()]).unwrap();
        assert_eq!(find_ffmpeg(Some(path), &tools, Some(&app)), None);
        // a real install on the PATH is found
        fs::write(tools.join("ffmpeg.exe"), b"real").unwrap();
        let path = std::env::join_paths([&app, &tools]).unwrap();
        assert_eq!(find_ffmpeg(Some(path), &app, None), Some(tools.join("ffmpeg.exe")));
    }
}
