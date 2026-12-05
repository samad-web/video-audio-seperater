use crate::env as dotenv;
use crate::extract::{self, ExtractOptions, OutputFormat, TrackSelection};
use crate::probe::{self, MediaInfo};
use crate::sarvam;
use std::error::Error;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const VERSION: &str = env!("CARGO_PKG_VERSION");

const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "mov", "webm", "avi", "flv", "wmv", "m4v", "ts", "mpg", "mpeg", "3gp",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliConfig {
    pub inputs: Vec<PathBuf>,
    pub output: Option<PathBuf>,
    pub format: OutputFormat,
    pub track: TrackSelection,
    pub split_video: bool,
    pub overwrite: bool,
    pub probe_only: bool,
    pub bitrate: Option<String>,
    pub quiet: bool,
    pub transcribe: bool,
    pub summarize: bool,
    pub lang: Option<String>,
    pub num_speakers: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliAction {
    Help,
    Version,
    Run(CliConfig),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliError(pub String);

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for CliError {}

pub fn usage_text() -> &'static str {
    "\
vasplit - Separate audio from small or multi-GB videos in constant memory

USAGE:
    vasplit [OPTIONS] <INPUT>...

ARGS:
    <INPUT>...               One or more video files or directories (top-level scan)

OPTIONS:
    -o, --output <PATH>      Output file (single input) or directory (single/batch)
    -f, --format <FORMAT>    copy (default), mp3, wav, flac, aac, opus
    -b, --bitrate <RATE>     Target bitrate when transcoding (e.g. 192k, 320k)
    -t, --track <INDEX>      Extract 0-based audio track index (default: 0)
        --all-tracks         Extract all audio tracks separately
        --split              Also write muted video (<name>_muted.<ext>)
    -y, --overwrite          Overwrite existing output files
        --probe-only         Show audio stream info without extracting
        --transcribe         Transcribe with Sarvam diarization (uses .env SARVAM_API_KEY)
        --summarize          Transcribe + extract details & summary via Sarvam LLM
        --lang <CODE>        Sarvam STT language (e.g. en-IN, hi-IN, unknown)
        --speakers <N>       Expected speaker count for diarization (1-20)
    -q, --quiet              Suppress progress output
    -h, --help               Print help information
    -V, --version            Print version"
}

fn next_value(iter: &mut impl Iterator<Item = OsString>, flag: &str) -> Result<OsString, CliError> {
    iter.next()
        .ok_or_else(|| CliError(format!("Flag {flag} requires a value. Run --help for usage.")))
}

pub fn parse_args<I>(args: I) -> Result<CliAction, CliError>
where
    I: IntoIterator<Item = OsString>,
{
    let mut iter = args.into_iter();
    let mut inputs = Vec::new();
    let mut output: Option<PathBuf> = None;
    let mut format = OutputFormat::AutoCopy;
    let mut track = TrackSelection::DefaultFirst;
    let mut track_explicit = false;
    let mut all_tracks = false;
    let mut split_video = false;
    let mut overwrite = false;
    let mut probe_only = false;
    let mut bitrate: Option<String> = None;
    let mut quiet = false;
    let mut transcribe = false;
    let mut summarize = false;
    let mut lang: Option<String> = None;
    let mut num_speakers: Option<u32> = None;
    let mut raw_positionals = false;

    while let Some(arg_os) = iter.next() {
        let arg = arg_os.to_string_lossy();
        if raw_positionals || !arg.starts_with('-') || arg == "-" {
            inputs.push(PathBuf::from(arg_os));
            continue;
        }

        match arg.as_ref() {
            "--" => raw_positionals = true,
            "-h" | "--help" => return Ok(CliAction::Help),
            "-V" | "--version" => return Ok(CliAction::Version),
            "--all-tracks" => all_tracks = true,
            "--split" => split_video = true,
            "-y" | "--overwrite" => overwrite = true,
            "--probe-only" => probe_only = true,
            "--transcribe" => transcribe = true,
            "--summarize" => {
                transcribe = true;
                summarize = true;
            }
            "--lang" => {
                let val = next_value(&mut iter, &arg)?;
                let s = val.to_string_lossy().trim().to_string();
                if s.is_empty() {
                    return Err(CliError("Language code cannot be empty.".to_string()));
                }
                lang = Some(s);
            }
            "--speakers" => {
                let val = next_value(&mut iter, &arg)?;
                let s = val.to_string_lossy();
                let n = s.parse::<u32>().map_err(|_| {
                    CliError(format!("Invalid speaker count '{s}'. Expected 1..=20."))
                })?;
                if !(1..=20).contains(&n) {
                    return Err(CliError("Speaker count must be between 1 and 20.".to_string()));
                }
                num_speakers = Some(n);
            }
            "-q" | "--quiet" => quiet = true,
            "-o" | "--output" => {
                let val = next_value(&mut iter, &arg)?;
                output = Some(PathBuf::from(val));
            }
            "-f" | "--format" => {
                let val = next_value(&mut iter, &arg)?;
                let s = val.to_string_lossy();
                format = OutputFormat::from_str(&s).ok_or_else(|| {
                    CliError(format!(
                        "Unsupported format '{s}'. Expected: copy, mp3, wav, flac, aac, opus."
                    ))
                })?;
            }
            "-b" | "--bitrate" => {
                let val = next_value(&mut iter, &arg)?;
                let s = val.to_string_lossy().trim().to_string();
                if s.is_empty() {
                    return Err(CliError("Bitrate cannot be empty.".to_string()));
                }
                bitrate = Some(s);
            }
            "-t" | "--track" => {
                let val = next_value(&mut iter, &arg)?;
                let s = val.to_string_lossy();
                let idx = s.parse::<usize>().map_err(|_| {
                    CliError(format!("Invalid track index '{s}'. Expected a non-negative integer."))
                })?;
                track = TrackSelection::Index(idx);
                track_explicit = true;
            }
            unknown => {
                return Err(CliError(format!(
                    "Unknown flag '{unknown}'. Run --help for usage."
                )));
            }
        }
    }

    if track_explicit && all_tracks {
        return Err(CliError(
            "Cannot combine --track and --all-tracks.".to_string(),
        ));
    }
    if all_tracks {
        track = TrackSelection::All;
    }
    if inputs.is_empty() {
        return Err(CliError(
            "No input video file or directory provided. Run --help for usage.".to_string(),
        ));
    }

    Ok(CliAction::Run(CliConfig {
        inputs,
        output,
        format,
        track,
        split_video,
        overwrite,
        probe_only,
        bitrate,
        quiet,
        transcribe,
        summarize,
        lang,
        num_speakers,
    }))
}

fn is_video_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| VIDEO_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

pub fn collect_inputs(paths: &[PathBuf]) -> Result<Vec<PathBuf>, CliError> {
    let mut resolved = Vec::new();
    for path in paths {
        let meta = fs::metadata(path).map_err(|e| {
            CliError(format!("Cannot access '{}': {e}", path.display()))
        })?;
        if meta.is_file() {
            resolved.push(path.clone());
        } else if meta.is_dir() {
            let mut dir_videos = Vec::new();
            let entries = fs::read_dir(path).map_err(|e| {
                CliError(format!("Cannot read directory '{}': {e}", path.display()))
            })?;
            for entry in entries {
                let entry = entry.map_err(|e| CliError(e.to_string()))?;
                let p = entry.path();
                if is_video_file(&p) {
                    dir_videos.push(p);
                }
            }
            dir_videos.sort();
            if dir_videos.is_empty() {
                return Err(CliError(format!(
                    "No video files found in directory '{}'.",
                    path.display()
                )));
            }
            resolved.extend(dir_videos);
        } else {
            return Err(CliError(format!(
                "Input '{}' is neither a file nor a directory.",
                path.display()
            )));
        }
    }
    Ok(resolved)
}

fn format_size(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= GIB {
        format!("{:.2} GiB", bytes as f64 / GIB)
    } else if bytes as f64 >= MIB {
        format!("{:.2} MiB", bytes as f64 / MIB)
    } else {
        format!("{bytes} B")
    }
}

fn write_probe_report(path: &Path, info: &MediaInfo, out: &mut dyn Write) {
    let dur = info
        .duration_us
        .map_or_else(|| "unknown".to_string(), |us| format!("{:.2}s", us as f64 / 1_000_000.0));
    let _ = writeln!(
        out,
        "{} | size={} | duration={} | audio_tracks={}",
        path.display(),
        format_size(info.size_bytes),
        dur,
        info.audio_streams.len()
    );
    for s in &info.audio_streams {
        let _ = writeln!(
            out,
            "  track {} (stream {}): codec={} channels={} sample_rate={}",
            s.audio_index,
            s.stream_index,
            s.codec,
            s.channels.map_or_else(|| "?".into(), |c| c.to_string()),
            s.sample_rate.map_or_else(|| "?".into(), |r| r.to_string()),
        );
    }
}

fn derived_text_path(audio_path: &Path, suffix: &str) -> PathBuf {
    let parent = audio_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stem = audio_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output");
    parent.join(format!("{stem}{suffix}"))
}

pub fn run_cli(action: CliAction, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let cfg = match action {
        CliAction::Help => {
            let _ = writeln!(out, "{}", usage_text());
            return 0;
        }
        CliAction::Version => {
            let _ = writeln!(out, "vasplit {VERSION}");
            return 0;
        }
        CliAction::Run(c) => c,
    };

    if let Err(e) = probe::check_tools() {
        let _ = writeln!(err, "Error: {e}");
        return 1;
    }

    let sarvam_cfg = if !cfg.probe_only && (cfg.transcribe || cfg.summarize) {
        if let Err(e) = probe::check_curl() {
            let _ = writeln!(err, "Error: {e}");
            return 1;
        }
        match dotenv::load_sarvam_config(cfg.lang.as_deref()) {
            Ok(sc) => Some(sc),
            Err(e) => {
                let _ = writeln!(err, "Error: {e}");
                return 1;
            }
        }
    } else {
        None
    };

    let files = match collect_inputs(&cfg.inputs) {
        Ok(f) => f,
        Err(e) => {
            let _ = writeln!(err, "Error: {e}");
            return 1;
        }
    };

    if !cfg.probe_only && files.len() > 1 {
        if let Some(out_path) = &cfg.output {
            let looks_like_dir = out_path.is_dir()
                || out_path.to_string_lossy().ends_with(['/', '\\'])
                || (!out_path.exists() && out_path.extension().is_none());
            if !looks_like_dir {
                let _ = writeln!(
                    err,
                    "Error: --output '{}' must be a directory when processing multiple videos ({} inputs).",
                    out_path.display(),
                    files.len()
                );
                return 1;
            }
        }
    }

    let opts = ExtractOptions {
        output: cfg.output,
        format: cfg.format,
        track: cfg.track,
        split_video: cfg.split_video,
        overwrite: cfg.overwrite,
        bitrate: cfg.bitrate,
        quiet: cfg.quiet,
    };

    let mut had_error = false;
    for file in &files {
        let info = match probe::inspect(file) {
            Ok(i) => i,
            Err(e) => {
                let _ = writeln!(err, "Error [{}]: {e}", file.display());
                had_error = true;
                continue;
            }
        };

        if cfg.probe_only {
            write_probe_report(file, &info, out);
            continue;
        }

        // In batch mode with a non-existing directory path (e.g. -o out_dir), ensure it exists as dir.
        let mut file_opts = opts.clone();
        if files.len() > 1 {
            if let Some(ref o) = file_opts.output {
                if !o.exists() {
                    if let Err(e) = fs::create_dir_all(o) {
                        let _ = writeln!(err, "Error creating output dir '{}': {e}", o.display());
                        return 1;
                    }
                }
                file_opts.output = Some(o.clone());
            }
        }

        match extract::extract_file(file, &info, &file_opts) {
            Ok(res) => {
                for a in &res.audio_outputs {
                    let _ = writeln!(out, "Audio: {}", a.display());
                }
                if let Some(v) = res.video_output {
                    let _ = writeln!(out, "Muted video: {}", v.display());
                }
                if let Some(ref sc) = sarvam_cfg {
                    for a in &res.audio_outputs {
                        let tx_json_path = derived_text_path(a, "_transcript.json");
                        let tx_txt_path = derived_text_path(a, "_transcript.txt");
                        let sum_path = derived_text_path(a, "_summary.md");

                        if !cfg.overwrite
                            && (tx_json_path.exists()
                                || tx_txt_path.exists()
                                || (cfg.summarize && sum_path.exists()))
                        {
                            let _ = writeln!(
                                err,
                                "Error [{}]: transcript/summary output already exists (pass --overwrite to replace)",
                                a.display()
                            );
                            had_error = true;
                            continue;
                        }

                        match sarvam::transcribe_diarized(
                            sc,
                            a,
                            info.duration_us,
                            cfg.num_speakers,
                            cfg.quiet,
                        ) {
                            Ok(tx) => {
                                let formatted = sarvam::format_diarized_transcript(&tx);
                                if let Err(e) = fs::write(&tx_json_path, &tx.raw_json)
                                    .and_then(|_| fs::write(&tx_txt_path, &formatted))
                                {
                                    let _ = writeln!(err, "Error writing transcript: {e}");
                                    had_error = true;
                                    continue;
                                }
                                let _ = writeln!(out, "Transcript (JSON): {}", tx_json_path.display());
                                let _ = writeln!(out, "Transcript (Text): {}", tx_txt_path.display());

                                if cfg.summarize {
                                    match sarvam::summarize_transcript(sc, &tx, cfg.quiet) {
                                        Ok(summary) => {
                                            if let Err(e) = fs::write(&sum_path, &summary) {
                                                let _ = writeln!(err, "Error writing summary: {e}");
                                                had_error = true;
                                            } else {
                                                let _ = writeln!(out, "Summary: {}", sum_path.display());
                                            }
                                        }
                                        Err(e) => {
                                            let _ = writeln!(err, "Error [{}]: {e}", a.display());
                                            had_error = true;
                                        }
                                    }
                                }
                            }
                            Err(e) => {
                                let _ = writeln!(err, "Error [{}]: {e}", a.display());
                                had_error = true;
                            }
                        }
                    }
                }
            }
            Err(e) => {
                let _ = writeln!(err, "Error [{}]: {e}", file.display());
                had_error = true;
            }
        }
    }

    if had_error { 1 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("vasplit_cli_{nanos}_{label}"));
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
        assert!(cmd.status().unwrap().success());
    }

    fn os_vec(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn test_batch_ac1_help_version_and_unknown_flag() {
        assert_eq!(parse_args(os_vec(&["--help"])).unwrap(), CliAction::Help);
        assert_eq!(parse_args(os_vec(&["-V"])).unwrap(), CliAction::Version);

        let mut out = Vec::new();
        let mut err = Vec::new();
        assert_eq!(run_cli(CliAction::Help, &mut out, &mut err), 0);
        assert!(String::from_utf8_lossy(&out).contains("USAGE:"));

        out.clear();
        assert_eq!(run_cli(CliAction::Version, &mut out, &mut err), 0);
        assert!(String::from_utf8_lossy(&out).contains("vasplit"));

        let bad = parse_args(os_vec(&["--bogus-flag", "a.mp4"])).unwrap_err();
        assert!(bad.0.contains("--help"));
    }

    #[test]
    fn test_batch_ac2_probe_only_prints_streams_without_writing() {
        let dir = unique_temp_dir("ac2");
        let vid = dir.join("sample.mp4");
        make_video(&vid, 2);

        let action = parse_args(os_vec(&["--probe-only", vid.to_str().unwrap()])).unwrap();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_cli(action, &mut out, &mut err);
        assert_eq!(code, 0);

        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("audio_tracks=2"));
        assert!(text.contains("codec=aac"));
        assert!(!dir.join("sample.m4a").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_batch_ac3_directory_batch_to_output_dir_and_reject_file_output() {
        let dir = unique_temp_dir("ac3");
        let in_dir = dir.join("videos");
        let out_dir = dir.join("audio_out");
        fs::create_dir_all(&in_dir).unwrap();

        let v1 = in_dir.join("one.mp4");
        let v2 = in_dir.join("two.mp4");
        make_video(&v1, 1);
        make_video(&v2, 1);
        fs::write(in_dir.join("notes.txt"), b"ignore me").unwrap();

        // Reject file-style -o when multiple inputs are resolved
        let bad_action = parse_args(os_vec(&[
            "-q",
            "-o",
            dir.join("single.mp3").to_str().unwrap(),
            in_dir.to_str().unwrap(),
        ]))
        .unwrap();
        let mut out = Vec::new();
        let mut err = Vec::new();
        assert_eq!(run_cli(bad_action, &mut out, &mut err), 1);
        assert!(String::from_utf8_lossy(&err).contains("must be a directory"));

        // Valid batch extraction into new output directory
        out.clear();
        err.clear();
        let ok_action = parse_args(os_vec(&[
            "-q",
            "-f",
            "mp3",
            "-o",
            out_dir.to_str().unwrap(),
            in_dir.to_str().unwrap(),
        ]))
        .unwrap();
        assert_eq!(run_cli(ok_action, &mut out, &mut err), 0);
        assert!(out_dir.join("one.mp3").exists());
        assert!(out_dir.join("two.mp3").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_batch_ac4_batch_continues_after_single_file_failure() {
        let dir = unique_temp_dir("ac4");
        let silent = dir.join("01_silent.mp4");
        let valid = dir.join("02_valid.mp4");
        make_video(&silent, 0);
        make_video(&valid, 1);

        let action = parse_args(os_vec(&[
            "-q",
            silent.to_str().unwrap(),
            valid.to_str().unwrap(),
        ]))
        .unwrap();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_cli(action, &mut out, &mut err);
        assert_eq!(code, 1);
        assert!(String::from_utf8_lossy(&err).contains("01_silent.mp4"));
        assert!(dir.join("02_valid.m4a").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_batch_edge_empty_dir_and_flag_validation() {
        let dir = unique_temp_dir("edge");
        fs::write(dir.join("readme.txt"), b"not a video").unwrap();

        let err = collect_inputs(&[dir.clone()]).unwrap_err();
        assert!(err.0.contains("No video files found"));

        let conflict = parse_args(os_vec(&["--track", "0", "--all-tracks", "a.mp4"])).unwrap_err();
        assert!(conflict.0.contains("Cannot combine"));

        let missing_input = parse_args(os_vec(&["--quiet"])).unwrap_err();
        assert!(missing_input.0.contains("No input"));

        let bad_speakers = parse_args(os_vec(&["--speakers", "0", "a.mp4"])).unwrap_err();
        assert!(bad_speakers.0.contains("between 1 and 20"));

        let sum_action = parse_args(os_vec(&[
            "--summarize",
            "--lang",
            "hi-IN",
            "--speakers",
            "2",
            "a.mp4",
        ]))
        .unwrap();
        match sum_action {
            CliAction::Run(c) => {
                assert!(c.transcribe);
                assert!(c.summarize);
                assert_eq!(c.lang.as_deref(), Some("hi-IN"));
                assert_eq!(c.num_speakers, Some(2));
            }
            _ => panic!("expected Run action"),
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
