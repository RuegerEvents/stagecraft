//! Local media decoded into fixed-size RGBA8 textures.
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use image::{ImageFormat, ImageReader, Limits};

const SIZE: u32 = 512;
const FRAME_BYTES: usize = SIZE as usize * SIZE as usize * 4;
const VIDEO_FPS: usize = 12;
const MAX_SECONDS: usize = 12;
const MAX_FRAMES: usize = VIDEO_FPS * MAX_SECONDS;
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_PIXELS: u64 = 16 * 1024 * 1024;
const DECODE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub struct Clip {
    pub frames: Vec<Vec<u8>>,
    pub fps: f32,
}

impl Clip {
    pub fn load(path: &Path) -> Result<Self, String> {
        Self::load_file(path).map_err(|error| format!("Could not load {}: {error}", path.display()))
    }

    fn load_file(path: &Path) -> Result<Self, String> {
        if !path.is_file() {
            return Err("Select a regular local image or video file".into());
        }
        let file = File::open(path).map_err(|error| error.to_string())?;
        let metadata = file.metadata().map_err(|error| error.to_string())?;
        if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
            return Err("Media must be a regular file no larger than 512 MiB".into());
        }

        let reader = ImageReader::new(BufReader::new(file)).with_guessed_format().map_err(|error| error.to_string())?;
        let clip = match reader.format() {
            Some(ImageFormat::Png | ImageFormat::Jpeg) => load_image(reader)?,
            _ => load_video(reader.into_inner().into_inner())?,
        };
        clip.validate()?;
        Ok(clip)
    }

    pub fn index(&self, seconds: f64) -> usize {
        if self.frames.len() <= 1 || !seconds.is_finite() || seconds <= 0. {
            return 0;
        }
        (seconds * f64::from(self.fps)).floor().rem_euclid(self.frames.len() as f64) as usize
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.fps.is_finite() || self.fps <= 0. || self.fps > VIDEO_FPS as f32 {
            return Err("Media must have a positive frame rate of at most 12 fps".into());
        }
        if self.frames.is_empty() {
            return Err("Media contains no frames".into());
        }
        if self.frames.len() > MAX_FRAMES || self.frames.len() as f32 / self.fps > MAX_SECONDS as f32 {
            return Err("Video must be at most 12 seconds long".into());
        }
        if self.frames.iter().any(|frame| frame.len() != FRAME_BYTES) {
            return Err("Invalid media frame size; expected 512 × 512 pixels in RGBA8".into());
        }
        Ok(())
    }
}

fn load_image(mut reader: ImageReader<BufReader<File>>) -> Result<Clip, String> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(MAX_PIXELS * 8);
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(|error| error.to_string())?;
    let (width, height) = image::ImageDecoder::dimensions(&decoder);
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err("Image exceeds the 16-megapixel source limit".into());
    }
    let image = image::DynamicImage::from_decoder(decoder).map_err(|error| error.to_string())?;
    let frame = image.resize_exact(SIZE, SIZE, image::imageops::FilterType::Triangle).into_rgba8().into_raw();
    Ok(Clip { frames: vec![frame], fps: 1. })
}

fn load_video(mut file: File) -> Result<Clip, String> {
    file.rewind().map_err(|error| error.to_string())?;
    let mut child = start_decoder(file)?;
    let stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();

    std::thread::scope(|scope| {
        let frames = scope.spawn(|| read_frames(BufReader::new(stdout)));
        let diagnostics = scope.spawn(|| {
            let mut messages = Vec::new();
            let _ = (&mut stderr).take(4096).read_to_end(&mut messages);
            let _ = io::copy(&mut stderr, &mut io::sink());
            messages
        });

        let status = wait_for_decoder(&mut child);
        if status.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let status = status?;
        let frames = frames.join().map_err(|_| "Could not read decoded video frames")??;
        let messages = diagnostics.join().map_err(|_| "Could not read FFmpeg diagnostics")?;
        if !status.success() {
            let messages = String::from_utf8_lossy(&messages);
            return Err(format!("FFmpeg could not decode the video ({status}): {}", messages.trim()));
        }
        Ok(Clip { frames, fps: VIDEO_FPS as f32 })
    })
}

fn start_decoder(file: File) -> Result<Child, String> {
    // A regular file passed as stdin remains seekable through fd:. Disallow other
    // protocols and container demuxers that can refer to additional media files.
    for executable in ["ffmpeg", "/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg", "/opt/local/bin/ffmpeg"] {
        let result = Command::new(executable)
            .env_remove("FFREPORT")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-xerror",
                "-max_alloc",
                &(MAX_PIXELS * 8).to_string(),
                "-filter_threads",
                "1",
                "-protocol_whitelist",
                "fd",
                "-format_whitelist",
                "mov,mp4,matroska,webm,avi,mpeg,mpegts,flv,ogg",
                "-threads",
                "1",
                "-max_pixels",
                &MAX_PIXELS.to_string(),
                "-fd",
                "0",
                "-i",
                "fd:",
                "-map",
                "0:V:0",
                "-vf",
                &format!("fps={VIDEO_FPS}:start_time=0:round=up:eof_action=pass,scale={SIZE}:{SIZE}"),
                // One extra frame detects an overlong video without buffering the rest.
                "-frames:v",
                &(MAX_FRAMES + 1).to_string(),
                "-threads:v",
                "1",
                "-c:v",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdin(file.try_clone().map_err(|error| error.to_string())?)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        match result {
            Ok(child) => return Ok(child),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("Could not start FFmpeg: {error}")),
        }
    }
    Err("Video files require FFmpeg with fd protocol support. Install FFmpeg and add it to PATH.".into())
}

fn wait_for_decoder(child: &mut Child) -> Result<ExitStatus, String> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            return Ok(status);
        }
        if started.elapsed() >= DECODE_TIMEOUT {
            return Err("FFmpeg took more than 30 seconds to decode the video".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn read_frames(mut reader: impl BufRead) -> Result<Vec<Vec<u8>>, String> {
    let mut frames = Vec::new();
    while !reader.fill_buf().map_err(|error| error.to_string())?.is_empty() {
        if frames.len() == MAX_FRAMES {
            return Err("Video must be at most 12 seconds long".into());
        }
        let mut frame = vec![0; FRAME_BYTES];
        reader.read_exact(&mut frame).map_err(|error| format!("Incomplete decoded video frame: {error}"))?;
        frames.push(frame);
    }
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Cursor;

    #[test]
    fn clip_loops_at_its_frame_rate() {
        let clip = Clip { frames: vec![vec![0; FRAME_BYTES]; 3], fps: 12. };
        assert!(clip.validate().is_ok());
        assert_eq!(clip.index(0.), 0);
        assert_eq!(clip.index(0.1), 1);
        assert_eq!(clip.index(0.2), 2);
        assert_eq!(clip.index(0.25), 0);
        assert_eq!(clip.index(f64::NAN), 0);
    }

    #[test]
    fn rejects_invalid_frames_and_frame_rates() {
        let clip = Clip { frames: vec![vec![0; FRAME_BYTES - 1]], fps: 12. };
        assert!(clip.validate().is_err());
        let clip = Clip { frames: vec![vec![0; FRAME_BYTES]], fps: f32::NAN };
        assert!(clip.validate().is_err());
        assert!(read_frames(Cursor::new(&[1, 2, 3])).is_err());
    }

    #[test]
    fn loads_local_png_and_jpeg_as_rgba() {
        let path = std::env::temp_dir().join(format!("beamcraft-media-{}.still", std::process::id()));
        for format in [ImageFormat::Png, ImageFormat::Jpeg] {
            let source = image::RgbImage::from_pixel(2, 1, image::Rgb([225, 30, 12]));
            source.save_with_format(&path, format).unwrap();
            let clip = Clip::load(&path);
            fs::remove_file(&path).unwrap();
            let clip = clip.unwrap();
            assert_eq!(clip.frames.len(), 1);
            assert_eq!(clip.frames[0].len(), FRAME_BYTES);
            assert!(clip.frames[0][0] > 200);
            assert_eq!(clip.frames[0][3], 255);
        }
    }

    #[test]
    fn decodes_a_seekable_movie_in_playback_order() {
        let path = std::env::temp_dir().join(format!("beamcraft-media-{}.mp4", std::process::id()));
        let result = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=64x64:r=12:d=0.25", "-c:v", "mpeg4", "-y"])
            .arg(&path)
            .status();
        let status = match result {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return,
            result => result.unwrap(),
        };
        assert!(status.success());
        let clip = Clip::load(&path);
        fs::remove_file(&path).unwrap();
        let clip = clip.unwrap();
        assert_eq!(clip.fps, 12.);
        assert_eq!(clip.frames.len(), 3);
        assert_ne!(clip.frames[0], clip.frames[1]);
    }
}
