mod extract;
mod probe;

use extract::{ExtractOptions, OutputFormat, TrackSelection};
use std::env;
use std::path::Path;
use std::process;

fn main() {
    if let Err(err) = probe::check_tools() {
        eprintln!("Error: {err}");
        process::exit(1);
    }

    let args: Vec<String> = env::args().skip(1).collect();
    let Some(path_str) = args.first() else {
        println!("Usage: vasplit <video-file>");
        return;
    };

    let path = Path::new(path_str);
    let info = match probe::inspect(path) {
        Ok(i) => i,
        Err(err) => {
            eprintln!("Error: {err}");
            process::exit(1);
        }
    };

    let opts = ExtractOptions {
        output: None,
        format: OutputFormat::AutoCopy,
        track: TrackSelection::DefaultFirst,
        split_video: false,
        overwrite: false,
        bitrate: None,
        quiet: false,
    };

    match extract::extract_file(path, &info, &opts) {
        Ok(res) => {
            for a in res.audio_outputs {
                println!("Audio: {}", a.display());
            }
            if let Some(v) = res.video_output {
                println!("Muted video: {}", v.display());
            }
        }
        Err(err) => {
            eprintln!("Error: {err}");
            process::exit(1);
        }
    }
}
