mod probe;

use std::env;
use std::path::Path;
use std::process;

fn main() {
    if let Err(err) = probe::check_tools() {
        eprintln!("Error: {err}");
        process::exit(1);
    }

    let args: Vec<String> = env::args().skip(1).collect();
    let Some(path) = args.first() else {
        println!("vasplit: provide a video path to inspect.");
        return;
    };

    match probe::inspect(Path::new(path)) {
        Ok(info) => {
            println!("Size: {} bytes", info.size_bytes);
            if let Some(us) = info.duration_us {
                println!("Duration: {:.2}s", us as f64 / 1_000_000.0);
            }
            println!("Audio tracks: {}", info.audio_streams.len());
            for s in &info.audio_streams {
                println!(
                    "  [{}] codec={} channels={} sample_rate={}",
                    s.audio_index,
                    s.codec,
                    s.channels.map_or("?".into(), |c| c.to_string()),
                    s.sample_rate.map_or("?".into(), |r| r.to_string())
                );
            }
        }
        Err(err) => {
            eprintln!("Error: {err}");
            process::exit(1);
        }
    }
}
