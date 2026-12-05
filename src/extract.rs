use crate::probe::{AudioStream, MediaInfo};
use std::error::Error;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    AutoCopy,
    Mp3,
    Wav,
    Flac,
    Aac,
    Opus,
}

impl OutputFormat {
    pub fn from_str(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "copy" | "auto" => Some(Self::AutoCopy),
            "mp3" => Some(Self::Mp3),
            "wav" => Some(Self::Wav),
            "flac" => Some(Self::Flac),
            "aac" | "m4a" => Some(Self::Aac),
            "opus" => Some(Self::Opus),
            _ => None,
        }
    }

    pub fn extension(self) -> Option<&'static str> {
        match self {
            Self::AutoCopy => None,
            Self::Mp3 => Some("mp3"),
            Self::Wav => Some("wav"),
            Self::Flac => Some("flac"),
            Self::Aac => Some("m4a"),
            Self::Opus => Some("opus"),
        }
    }
}

#[allow(dead_code)] // Variants Index/All wired in batch-and-cli-ergonomics CLI parser
#[allow(dead_code)] // Variants Index and All are wired to CLI flags in batch-and-cli-ergonomics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackSelection {
    DefaultFirst,
    Index(usize),
    All,
}

#[derive(Debug, Clone)]
pub struct ExtractOptions {
    pub output: Option<PathBuf>,
    pub format: OutputFormat,
    pub track: TrackSelection,
    pub split_video: bool,
    pub overwrite: bool,
    pub bitrate: Option<String>,
    pub quiet: bool,
}

impl Default for ExtractOptions {
    fn default() -> Self {
        Self {
            output: None,
            format: OutputFormat::AutoCopy,
            track: TrackSelection::DefaultFirst,
            split_video: false,
            overwrite: false,
            bitrate: None,
            quiet: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractResult {
    pub audio_outputs: Vec<PathBuf>,
    pub video_output: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtractError {
    NoAudioStreams(String),
    TrackOutOfRange { requested: usize, available: usize },
    OutputExists(PathBuf),
    InvalidOption(String),
    Io(String),
    FfmpegFailed(String),
}

impl fmt::Display for ExtractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAudioStreams(path) => write!(f, "No audio streams found in: {path}"),
            Self::TrackOutOfRange {
                requested,
                available,
            } => write!(
                f,
                "Audio track {requested} out of range (available tracks: 0..{available})."
            ),
            Self::OutputExists(path) => write!(
                f,
                "Output file already exists: {} (pass --overwrite to replace)",
                path.display()
            ),
            Self::InvalidOption(msg) => write!(f, "{msg}"),
            Self::Io(msg) => write!(f, "I/O error: {msg}"),
            Self::FfmpegFailed(msg) => write!(f, "ffmpeg failed: {msg}"),
        }
    }
}

impl Error for ExtractError {}

pub fn default_extension_for_codec(codec: &str) -> &'static str {
    let c = codec.to_ascii_lowercase();
    if c.starts_with("pcm_") {
        return "wav";
    }
    match c.as_str() {
        "aac" | "alac" => "m4a",
        "mp3" | "mp3float" => "mp3",
        "opus" => "opus",
        "flac" => "flac",
        "vorbis" => "ogg",
        "ac3" => "ac3",
        "eac3" => "eac3",
        "dts" => "dts",
        "wmav1" | "wmav2" | "wmapro" => "wma",
        _ => "mka",
    }
}

fn codec_matches_extension(codec: &str, ext: &str) -> bool {
    let ext = ext.to_ascii_lowercase();
    let native = default_extension_for_codec(codec);
    if ext == native {
        return true;
    }
    matches!(
        (codec.to_ascii_lowercase().as_str(), ext.as_str()),
        ("aac", "aac") | ("opus", "ogg") | (_, "mka")
    )
}

fn resolve_tracks<'a>(
    streams: &'a [AudioStream],
    selection: TrackSelection,
    input: &Path,
) -> Result<Vec<&'a AudioStream>, ExtractError> {
    if streams.is_empty() {
        return Err(ExtractError::NoAudioStreams(input.display().to_string()));
    }
    match selection {
        TrackSelection::DefaultFirst => Ok(vec![&streams[0]]),
        TrackSelection::Index(idx) => streams
            .get(idx)
            .map(|s| vec![s])
            .ok_or(ExtractError::TrackOutOfRange {
                requested: idx,
                available: streams.len(),
            }),
        TrackSelection::All => Ok(streams.iter().collect()),
    }
}

fn resolve_audio_target(
    input: &Path,
    stream: &AudioStream,
    multiple_tracks: bool,
    opts: &ExtractOptions,
) -> Result<(PathBuf, OutputFormat), ExtractError> {
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output");

    if let Some(out) = &opts.output {
        let treat_as_dir = out.is_dir()
            || out
                .to_string_lossy()
                .ends_with(['/', '\\']);

        if !treat_as_dir {
            if multiple_tracks {
                return Err(ExtractError::InvalidOption(
                    "When extracting --all-tracks, --output must be a directory.".to_string(),
                ));
            }
            let effective_format = match opts.format {
                OutputFormat::AutoCopy => {
                    if let Some(ext) = out.extension().and_then(|e| e.to_str()) {
                        if codec_matches_extension(&stream.codec, ext) {
                            OutputFormat::AutoCopy
                        } else {
                            OutputFormat::from_str(ext).unwrap_or(OutputFormat::AutoCopy)
                        }
                    } else {
                        OutputFormat::AutoCopy
                    }
                }
                explicit => explicit,
            };
            return Ok((out.clone(), effective_format));
        }

        let ext = opts
            .format
            .extension()
            .unwrap_or_else(|| default_extension_for_codec(&stream.codec));
        let filename = if multiple_tracks {
            format!("{stem}_track{}.{ext}", stream.audio_index)
        } else {
            format!("{stem}.{ext}")
        };
        return Ok((out.join(filename), opts.format));
    }

    let parent = input
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let ext = opts
        .format
        .extension()
        .unwrap_or_else(|| default_extension_for_codec(&stream.codec));
    let filename = if multiple_tracks {
        format!("{stem}_track{}.{ext}", stream.audio_index)
    } else {
        format!("{stem}.{ext}")
    };
    Ok((parent.join(filename), opts.format))
}

fn resolve_muted_video_target(input: &Path, opts: &ExtractOptions) -> PathBuf {
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video");
    let ext = input
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mp4");
    let filename = format!("{stem}_muted.{ext}");

    if let Some(out) = &opts.output {
        if out.is_dir() || out.to_string_lossy().ends_with(['/', '\\']) {
            return out.join(filename);
        }
        if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
            return parent.join(filename);
        }
    }

    let parent = input
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    parent.join(filename)
}

pub fn build_audio_ffmpeg_args(
    input: &Path,
    output: &Path,
    audio_index: usize,
    format: OutputFormat,
    bitrate: Option<&str>,
    overwrite: bool,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-progress".into(),
        "pipe:1".into(),
        "-nostats".into(),
        if overwrite { "-y" } else { "-n" }.into(),
        "-i".into(),
        input.as_os_str().to_owned(),
        "-map".into(),
        format!("0:a:{audio_index}").into(),
        "-vn".into(),
    ];

    match format {
        OutputFormat::AutoCopy => {
            args.extend(["-c:a".into(), "copy".into()]);
        }
        OutputFormat::Mp3 => {
            args.extend(["-c:a".into(), "libmp3lame".into()]);
            if let Some(br) = bitrate {
                args.extend(["-b:a".into(), br.into()]);
            } else {
                args.extend(["-q:a".into(), "2".into()]);
            }
        }
        OutputFormat::Wav => {
            args.extend(["-c:a".into(), "pcm_s16le".into()]);
        }
        OutputFormat::Flac => {
            args.extend(["-c:a".into(), "flac".into()]);
        }
        OutputFormat::Aac => {
            args.extend([
                "-c:a".into(),
                "aac".into(),
                "-b:a".into(),
                bitrate.unwrap_or("192k").into(),
            ]);
        }
        OutputFormat::Opus => {
            args.extend([
                "-c:a".into(),
                "libopus".into(),
                "-b:a".into(),
                bitrate.unwrap_or("128k").into(),
            ]);
        }
    }

    args.push(output.as_os_str().to_owned());
    args
}

pub fn build_muted_video_ffmpeg_args(
    input: &Path,
    output: &Path,
    overwrite: bool,
) -> Vec<OsString> {
    vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-progress".into(),
        "pipe:1".into(),
        "-nostats".into(),
        if overwrite { "-y" } else { "-n" }.into(),
        "-i".into(),
        input.as_os_str().to_owned(),
        "-an".into(),
        "-c:v".into(),
        "copy".into(),
        output.as_os_str().to_owned(),
    ]
}

fn ensure_parent_dir(path: &Path) -> Result<(), ExtractError> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|e| ExtractError::Io(e.to_string()))?;
    }
    Ok(())
}

fn format_progress_line(
    label: &str,
    out_us: u64,
    duration_us: Option<u64>,
    speed: &str,
) -> (Option<u64>, String) {
    if let Some(total) = duration_us.filter(|&d| d > 0) {
        let pct = ((out_us as u128 * 100) / total as u128).min(100) as u64;
        let spd = if speed.is_empty() { "" } else { speed };
        (Some(pct), format!("\r{label}: {pct:3}% {spd}   "))
    } else {
        let secs = out_us as f64 / 1_000_000.0;
        (None, format!("\r{label}: {secs:.1}s processed   "))
    }
}

fn run_ffmpeg_with_progress(
    args: &[OsString],
    output: &Path,
    duration_us: Option<u64>,
    label: &str,
    overwrite: bool,
    quiet: bool,
) -> Result<(), ExtractError> {
    let pre_existed = output.exists();
    if pre_existed && !overwrite {
        return Err(ExtractError::OutputExists(output.to_path_buf()));
    }
    ensure_parent_dir(output)?;

    let mut child = Command::new("ffmpeg")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| ExtractError::Io(format!("failed to spawn ffmpeg: {e}")))?;

    let stderr = child.stderr.take();
    let stderr_handle = thread::spawn(move || {
        let mut buf = String::new();
        if let Some(mut s) = stderr {
            let _ = s.read_to_string(&mut buf);
        }
        buf
    });

    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        let mut last_out_us: u64 = 0;
        let mut last_speed = String::new();
        let mut last_pct: Option<u64> = None;

        for line_res in reader.lines() {
            let Ok(line) = line_res else { break };
            if let Some((key, val)) = line.split_once('=') {
                match key {
                    "out_time_us" => {
                        if let Ok(us) = val.parse::<u64>() {
                            last_out_us = us;
                        }
                    }
                    "speed" => {
                        last_speed = val.trim().to_string();
                    }
                    "progress" if !quiet => {
                        let (pct, text) =
                            format_progress_line(label, last_out_us, duration_us, &last_speed);
                        let should_print = match pct {
                            Some(p) => last_pct != Some(p) || val == "end",
                            None => val == "continue" || val == "end",
                        };
                        if should_print {
                            if pct.is_some() {
                                last_pct = pct;
                            }
                            eprint!("{text}");
                            let _ = io::stderr().flush();
                        }
                        if val == "end" {
                            eprintln!();
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    let status = child
        .wait()
        .map_err(|e| ExtractError::Io(format!("failed waiting on ffmpeg: {e}")))?;
    let stderr_text = stderr_handle.join().unwrap_or_default();

    if !status.success() {
        if !pre_existed && output.exists() {
            let _ = fs::remove_file(output);
        }
        let msg = stderr_text.trim();
        return Err(ExtractError::FfmpegFailed(if msg.is_empty() {
            format!("exit code {status}")
        } else {
            msg.to_string()
        }));
    }

    Ok(())
}

/// Streams audio (and optional muted video) from `input` to disk using constant O(1) RAM.
pub fn extract_file(
    input: &Path,
    info: &MediaInfo,
    opts: &ExtractOptions,
) -> Result<ExtractResult, ExtractError> {
    let targets = resolve_tracks(&info.audio_streams, opts.track, input)?;
    let multiple_tracks = targets.len() > 1;

    let mut planned_audio = Vec::with_capacity(targets.len());
    for stream in targets {
        let (out_path, fmt) = resolve_audio_target(input, stream, multiple_tracks, opts)?;
        if out_path.exists() && !opts.overwrite {
            return Err(ExtractError::OutputExists(out_path));
        }
        planned_audio.push((stream.audio_index, out_path, fmt));
    }

    let muted_video_target = if opts.split_video {
        let vpath = resolve_muted_video_target(input, opts);
        if vpath.exists() && !opts.overwrite {
            return Err(ExtractError::OutputExists(vpath));
        }
        Some(vpath)
    } else {
        None
    };

    let mut audio_outputs = Vec::with_capacity(planned_audio.len());
    for (audio_idx, out_path, fmt) in planned_audio {
        let args = build_audio_ffmpeg_args(
            input,
            &out_path,
            audio_idx,
            fmt,
            opts.bitrate.as_deref(),
            opts.overwrite,
        );
        let label = format!(
            "Extracting {}",
            out_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("audio")
        );
        run_ffmpeg_with_progress(
            &args,
            &out_path,
            info.duration_us,
            &label,
            opts.overwrite,
            opts.quiet,
        )?;
        audio_outputs.push(out_path);
    }

    let video_output = if let Some(vpath) = muted_video_target {
        let args = build_muted_video_ffmpeg_args(input, &vpath, opts.overwrite);
        let label = format!(
            "Splitting {}",
            vpath
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("video")
        );
        run_ffmpeg_with_progress(
            &args,
            &vpath,
            info.duration_us,
            &label,
            opts.overwrite,
            opts.quiet,
        )?;
        Some(vpath)
    } else {
        None
    };

    Ok(ExtractResult {
        audio_outputs,
        video_output,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("vasplit_ext_{nanos}_{label}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_video(path: &Path, audio_tracks: usize) {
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
        let status = cmd.status().unwrap();
        assert!(status.success());
    }

    #[test]
    fn test_extract_ac1_default_stream_copy_and_codec_ext() {
        assert_eq!(default_extension_for_codec("aac"), "m4a");
        assert_eq!(default_extension_for_codec("opus"), "opus");
        assert_eq!(default_extension_for_codec("pcm_s24le"), "wav");
        assert_eq!(default_extension_for_codec("unknown_xyz"), "mka");

        let dir = unique_temp_dir("ac1");
        let input = dir.join("clip.mp4");
        make_video(&input, 1);

        let info = probe::inspect(&input).unwrap();
        let opts = ExtractOptions {
            quiet: true,
            ..Default::default()
        };
        let res = extract_file(&input, &info, &opts).unwrap();
        assert_eq!(res.audio_outputs, vec![dir.join("clip.m4a")]);
        assert!(res.video_output.is_none());

        let out_info = probe::inspect(&res.audio_outputs[0]).unwrap();
        assert_eq!(out_info.audio_streams.len(), 1);
        assert_eq!(out_info.audio_streams[0].codec, "aac");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_extract_ac2_transcode_mp3_and_wav() {
        let dir = unique_temp_dir("ac2");
        let input = dir.join("clip.mp4");
        make_video(&input, 1);
        let info = probe::inspect(&input).unwrap();

        let mp3_out = dir.join("out.mp3");
        let res_mp3 = extract_file(
            &input,
            &info,
            &ExtractOptions {
                output: Some(mp3_out.clone()),
                format: OutputFormat::Mp3,
                quiet: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(res_mp3.audio_outputs, vec![mp3_out.clone()]);
        assert_eq!(probe::inspect(&mp3_out).unwrap().audio_streams[0].codec, "mp3");

        let wav_out = dir.join("out.wav");
        let res_wav = extract_file(
            &input,
            &info,
            &ExtractOptions {
                output: Some(wav_out.clone()),
                format: OutputFormat::AutoCopy, // inferred from .wav extension
                quiet: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(res_wav.audio_outputs, vec![wav_out.clone()]);
        assert!(probe::inspect(&wav_out).unwrap().audio_streams[0]
            .codec
            .starts_with("pcm_"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_extract_ac3_multi_track_and_out_of_range() {
        let dir = unique_temp_dir("ac3");
        let input = dir.join("dual.mp4");
        make_video(&input, 2);
        let info = probe::inspect(&input).unwrap();
        assert_eq!(info.audio_streams.len(), 2);

        let err = extract_file(
            &input,
            &info,
            &ExtractOptions {
                track: TrackSelection::Index(5),
                quiet: true,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(
            err,
            ExtractError::TrackOutOfRange {
                requested: 5,
                available: 2
            }
        );

        let res = extract_file(
            &input,
            &info,
            &ExtractOptions {
                track: TrackSelection::All,
                quiet: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            res.audio_outputs,
            vec![dir.join("dual_track0.m4a"), dir.join("dual_track1.m4a")]
        );
        assert!(res.audio_outputs.iter().all(|p| p.exists()));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_extract_ac4_split_writes_audio_and_muted_video() {
        let dir = unique_temp_dir("ac4");
        let input = dir.join("movie.mp4");
        make_video(&input, 1);
        let info = probe::inspect(&input).unwrap();

        let res = extract_file(
            &input,
            &info,
            &ExtractOptions {
                split_video: true,
                quiet: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(res.audio_outputs, vec![dir.join("movie.m4a")]);
        let muted = res.video_output.unwrap();
        assert_eq!(muted, dir.join("movie_muted.mp4"));
        assert!(probe::inspect(&muted).unwrap().audio_streams.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_extract_ac5_overwrite_guard_and_cleanup_on_failure() {
        let dir = unique_temp_dir("ac5");
        let input = dir.join("clip.mp4");
        make_video(&input, 1);
        let info = probe::inspect(&input).unwrap();

        let target = dir.join("clip.m4a");
        fs::write(&target, b"existing").unwrap();

        let err = extract_file(
            &input,
            &info,
            &ExtractOptions {
                overwrite: false,
                quiet: true,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(err, ExtractError::OutputExists(target.clone()));
        assert_eq!(fs::read(&target).unwrap(), b"existing");

        let res = extract_file(
            &input,
            &info,
            &ExtractOptions {
                overwrite: true,
                quiet: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(res.audio_outputs, vec![target.clone()]);
        assert!(fs::metadata(&target).unwrap().len() > 100);

        // Verify failed ffmpeg run cleans up non-existent target
        let bad_target = dir.join("should_not_remain.mp3");
        let bad_args = build_audio_ffmpeg_args(
            &dir.join("missing.mp4"),
            &bad_target,
            0,
            OutputFormat::Mp3,
            None,
            false,
        );
        let fail = run_ffmpeg_with_progress(&bad_args, &bad_target, None, "test", false, true);
        assert!(fail.is_err());
        assert!(!bad_target.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_extract_edge_no_audio_stream_and_unknown_duration_progress() {
        let dir = unique_temp_dir("edge");
        let silent = dir.join("silent.mp4");
        make_video(&silent, 0);
        let info = probe::inspect(&silent).unwrap();

        let err = extract_file(
            &silent,
            &info,
            &ExtractOptions {
                quiet: true,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(matches!(err, ExtractError::NoAudioStreams(_)));

        // Unknown duration (duration_us = None) still succeeds cleanly
        let sound = dir.join("sound.mp4");
        make_video(&sound, 1);
        let mut info_unknown_dur = probe::inspect(&sound).unwrap();
        info_unknown_dur.duration_us = None;
        let res = extract_file(
            &sound,
            &info_unknown_dur,
            &ExtractOptions {
                quiet: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(res.audio_outputs[0].exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_extract_ac6_progress_formatting() {
        let (pct, line) = format_progress_line("Extracting a.m4a", 500_000, Some(1_000_000), "12.5x");
        assert_eq!(pct, Some(50));
        assert!(line.contains("50%"));
        assert!(line.contains("12.5x"));

        let (pct_capped, _) = format_progress_line("Extracting a.m4a", 2_000_000, Some(1_000_000), "1x");
        assert_eq!(pct_capped, Some(100));

        let (pct_none, fallback) = format_progress_line("Extracting a.m4a", 2_500_000, None, "");
        assert_eq!(pct_none, None);
        assert!(fallback.contains("2.5s processed"));
    }
}
