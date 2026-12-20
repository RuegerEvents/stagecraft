//! Streaming H.264 MP4 encoder backed by a local FFmpeg process.
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
};

pub struct Encoder {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    temp: Option<tempfile::TempPath>,
    overwrite: bool,
    destination: PathBuf,
    frame_bytes: usize,
}

impl Encoder {
    pub fn new(path: &Path, width: u32, height: u32, fps: u32, overwrite: bool) -> Result<Self, String> {
        if width == 0 || height == 0 || !width.is_multiple_of(2) || !height.is_multiple_of(2) || fps == 0 {
            return Err("Video dimensions must be positive and even, and frame rate must be positive".into());
        }
        let destination = path.to_path_buf();
        if !overwrite && destination.exists() {
            return Err(format!("{} already exists", path.display()));
        }
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let temp = tempfile::Builder::new()
            .prefix(".beamcraft-")
            .suffix(".mp4")
            .tempfile_in(parent)
            .map_err(|e| format!("Cannot create video in {}: {e}", parent.display()))?
            .into_temp_path();
        let mut child = None;
        for executable in ["ffmpeg", "/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg", "/opt/local/bin/ffmpeg"] {
            match Command::new(executable)
                .env_remove("FFREPORT")
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-nostdin",
                    "-y",
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "rgba",
                    "-video_size",
                    &format!("{width}x{height}"),
                    "-framerate",
                    &fps.to_string(),
                    "-i",
                    "pipe:0",
                    "-an",
                    "-vf",
                    "scale=in_range=full:out_range=tv:out_color_matrix=bt709",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "slow",
                    "-crf",
                    "16",
                    "-pix_fmt",
                    "yuv420p",
                    "-color_primaries",
                    "bt709",
                    "-color_trc",
                    "bt709",
                    "-colorspace",
                    "bt709",
                    "-movflags",
                    "+faststart",
                    "-f",
                    "mp4",
                ])
                .arg(&temp)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::inherit())
                .spawn()
            {
                Ok(c) => {
                    child = Some(c);
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(format!("Could not start FFmpeg: {e}")),
            }
        }
        let mut child = child.ok_or_else(|| {
            "FFmpeg is required to export video. Install it and add it to PATH (on macOS: brew install ffmpeg)."
                .to_string()
        })?;
        let stdin = child.stdin.take();
        Ok(Self {
            child: Some(child),
            stdin,
            temp: Some(temp),
            overwrite,
            destination,
            frame_bytes: width as usize * height as usize * 4,
        })
    }

    pub fn frame(&mut self, rgba: &[u8]) -> Result<(), String> {
        if rgba.len() != self.frame_bytes {
            return Err(format!("Invalid frame size: expected {} RGBA bytes", self.frame_bytes));
        }
        self.stdin
            .as_mut()
            .ok_or("Encoder is already closed")?
            .write_all(rgba)
            .map_err(|e| format!("Could not send frame to FFmpeg: {e}"))
    }

    pub fn finish(mut self) -> Result<(), String> {
        self.stdin.take();
        let status = self
            .child
            .take()
            .ok_or("Encoder is already closed")?
            .wait()
            .map_err(|e| format!("Could not wait for FFmpeg: {e}"))?;
        if !status.success() {
            return Err(format!("FFmpeg failed to encode video ({status})"));
        }
        let temp = self.temp.take().unwrap();
        if self.overwrite { temp.persist(&self.destination) } else { temp.persist_noclobber(&self.destination) }
            .map_err(|e| format!("Could not publish video: {e}"))?;
        Ok(())
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        self.stdin.take();
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
