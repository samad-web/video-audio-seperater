use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioStream {
    pub stream_index: usize,
    pub audio_index: usize,
    pub codec: String,
    pub channels: Option<u32>,
    pub sample_rate: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaInfo {
    pub duration_us: Option<u64>,
    pub size_bytes: u64,
    pub audio_streams: Vec<AudioStream>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeError {
    ToolMissing(String),
    InputNotFound(String),
    NotAFile(String),
    Io(String),
    ProbeFailed(String),
}

impl fmt::Display for ProbeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProbeError::ToolMissing(tool) => {
                write!(f, "Required tool '{tool}' not found on PATH.")
            }
            ProbeError::InputNotFound(path) => write!(f, "Input file not found: {path}"),
            ProbeError::NotAFile(path) => write!(f, "Input path is not a file: {path}"),
            ProbeError::Io(msg) => write!(f, "I/O error: {msg}"),
            ProbeError::ProbeFailed(msg) => write!(f, "ffprobe failed: {msg}"),
        }
    }
}

impl Error for ProbeError {}

pub fn check_tools() -> Result<(), ProbeError> {
    check_tool("ffmpeg")?;
    check_tool("ffprobe")?;
    Ok(())
}

pub fn check_curl() -> Result<(), ProbeError> {
    check_tool("curl")
}

pub fn check_tool(name: &str) -> Result<(), ProbeError> {
    match Command::new(name)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(status) if status.success() => Ok(()),
        Ok(_) => Err(ProbeError::ToolMissing(name.to_string())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            Err(ProbeError::ToolMissing(name.to_string()))
        }
        Err(e) => Err(ProbeError::Io(format!("failed to run {name}: {e}"))),
    }
}

/// Inspects container duration, file size, and audio streams without reading media bytes into RAM.
pub fn inspect(path: &Path) -> Result<MediaInfo, ProbeError> {
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(ProbeError::InputNotFound(path.display().to_string()));
        }
        Err(e) => return Err(ProbeError::Io(e.to_string())),
    };
    if !meta.is_file() {
        return Err(ProbeError::NotAFile(path.display().to_string()));
    }

    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration:stream=index,codec_type,codec_name,channels,sample_rate",
            "-of",
            "default=noprint_wrappers=0",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                ProbeError::ToolMissing("ffprobe".to_string())
            } else {
                ProbeError::Io(format!("failed to spawn ffprobe: {e}"))
            }
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(ProbeError::ProbeFailed(if stderr.is_empty() {
            format!("exit code {}", output.status)
        } else {
            stderr
        }));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_ffprobe_output(&stdout, meta.len())
}

pub fn parse_ffprobe_output(raw: &str, size_bytes: u64) -> Result<MediaInfo, ProbeError> {
    #[derive(Default)]
    struct PendingStream {
        index: Option<usize>,
        codec_type: Option<String>,
        codec_name: Option<String>,
        channels: Option<u32>,
        sample_rate: Option<u32>,
    }

    let mut duration_us = None;
    let mut audio_streams = Vec::new();
    let mut in_stream = false;
    let mut in_format = false;
    let mut current = PendingStream::default();

    for raw_line in raw.lines() {
        let line = raw_line.trim();
        match line {
            "[STREAM]" => {
                in_stream = true;
                current = PendingStream::default();
            }
            "[/STREAM]" => {
                if in_stream && current.codec_type.as_deref() == Some("audio") {
                    let stream_index = current.index.ok_or_else(|| {
                        ProbeError::ProbeFailed("audio stream missing index".to_string())
                    })?;
                    let codec = current
                        .codec_name
                        .take()
                        .unwrap_or_else(|| "unknown".to_string());
                    audio_streams.push(AudioStream {
                        stream_index,
                        audio_index: audio_streams.len(),
                        codec,
                        channels: current.channels,
                        sample_rate: current.sample_rate,
                    });
                }
                in_stream = false;
            }
            "[FORMAT]" => in_format = true,
            "[/FORMAT]" => in_format = false,
            _ => {
                let Some((key, val)) = line.split_once('=') else {
                    continue;
                };
                if in_stream {
                    match key {
                        "index" => current.index = val.parse().ok(),
                        "codec_type" => current.codec_type = Some(val.to_string()),
                        "codec_name" => current.codec_name = Some(val.to_string()),
                        "channels" => current.channels = val.parse().ok(),
                        "sample_rate" => current.sample_rate = val.parse().ok(),
                        _ => {}
                    }
                } else if in_format && key == "duration" {
                    if let Ok(secs) = val.parse::<f64>() {
                        if secs.is_finite() && secs >= 0.0 {
                            duration_us = Some((secs * 1_000_000.0).round() as u64);
                        }
                    }
                }
            }
        }
    }

    Ok(MediaInfo {
        duration_us,
        size_bytes,
        audio_streams,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_path(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("vasplit_{nanos}_{name}"))
    }

    fn make_synthetic_video(path: &Path, audio_tracks: usize) {
        let mut cmd = Command::new("ffmpeg");
        cmd.args([
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=1:size=160x120:rate=1",
        ]);
        for idx in 0..audio_tracks {
            let freq = 440 + idx * 220;
            cmd.args(["-f", "lavfi", "-i", &format!("sine=frequency={freq}:duration=1")]);
        }
        cmd.args(["-map", "0:v"]);
        for idx in 0..audio_tracks {
            cmd.args(["-map", &format!("{}:a", idx + 1)]);
        }
        cmd.args(["-c:v", "libx264"]);
        if audio_tracks > 0 {
            cmd.args(["-c:a", "aac"]);
        }
        cmd.arg(path);

        let status = cmd.status().expect("ffmpeg must run to create test fixture");
        assert!(status.success(), "ffmpeg fixture generation failed");
    }

    #[test]
    fn test_probe_ac1_check_tools_succeeds() {
        assert!(check_tools().is_ok());
    }

    #[test]
    fn test_probe_ac2_missing_tool_error() {
        let err = check_tool("definitely_missing_vasplit_binary").unwrap_err();
        assert_eq!(
            err,
            ProbeError::ToolMissing("definitely_missing_vasplit_binary".to_string())
        );
    }

    #[test]
    fn test_probe_ac3_parse_ffprobe_output_multi_stream_and_duration() {
        let raw = "\
[STREAM]\r
index=0\r
codec_name=h264\r
codec_type=video\r
[/STREAM]\r
[STREAM]\r
index=1\r
codec_name=aac\r
codec_type=audio\r
sample_rate=48000\r
channels=2\r
[/STREAM]\r
[STREAM]\r
index=2\r
codec_name=opus\r
codec_type=audio\r
sample_rate=48000\r
channels=6\r
[/STREAM]\r
[FORMAT]\r
duration=123.450000\r
[/FORMAT]\r
";
        let info = parse_ffprobe_output(raw, 5_368_709_120).unwrap();
        assert_eq!(info.size_bytes, 5_368_709_120);
        assert_eq!(info.duration_us, Some(123_450_000));
        assert_eq!(info.audio_streams.len(), 2);
        assert_eq!(
            info.audio_streams[0],
            AudioStream {
                stream_index: 1,
                audio_index: 0,
                codec: "aac".to_string(),
                channels: Some(2),
                sample_rate: Some(48000),
            }
        );
        assert_eq!(
            info.audio_streams[1],
            AudioStream {
                stream_index: 2,
                audio_index: 1,
                codec: "opus".to_string(),
                channels: Some(6),
                sample_rate: Some(48000),
            }
        );
    }

    #[test]
    fn test_probe_ac3_inspect_synthetic_video() {
        let path = unique_temp_path("single.mp4");
        make_synthetic_video(&path, 1);
        let info = inspect(&path).unwrap();
        let _ = fs::remove_file(&path);

        assert!(info.size_bytes > 0);
        assert!(info.duration_us.unwrap_or(0) >= 900_000);
        assert_eq!(info.audio_streams.len(), 1);
        assert_eq!(info.audio_streams[0].codec, "aac");
        assert_eq!(info.audio_streams[0].audio_index, 0);
        assert_eq!(info.audio_streams[0].channels, Some(1));
        assert_eq!(info.audio_streams[0].sample_rate, Some(44100));
    }

    #[test]
    fn test_probe_ac4_special_chars_and_silent_video() {
        let path = unique_temp_path("video & (test) [1].mp4");
        make_synthetic_video(&path, 0);
        let info = inspect(&path).unwrap();
        let _ = fs::remove_file(&path);

        assert!(info.audio_streams.is_empty());
        assert!(info.duration_us.is_some());
    }

    #[test]
    fn test_probe_edge_nonexistent_directory_and_corrupt() {
        let missing = unique_temp_path("does_not_exist.mp4");
        assert!(matches!(inspect(&missing), Err(ProbeError::InputNotFound(_))));

        let dir = std::env::temp_dir();
        assert!(matches!(inspect(&dir), Err(ProbeError::NotAFile(_))));

        let corrupt = unique_temp_path("corrupt.mp4");
        fs::write(&corrupt, b"not a real video file").unwrap();
        let res = inspect(&corrupt);
        let _ = fs::remove_file(&corrupt);
        assert!(matches!(res, Err(ProbeError::ProbeFailed(_))));
    }
}
