mod cli;
mod env;
mod extract;
mod json;
mod probe;
mod sarvam;

use std::env as std_env;
use std::io;
use std::process;

fn main() {
    let mut stdout = io::stdout();
    let mut stderr = io::stderr();

    let action = match cli::parse_args(std_env::args_os().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("Error: {e}");
            process::exit(1);
        }
    };

    let code = cli::run_cli(action, &mut stdout, &mut stderr);
    if code != 0 {
        process::exit(code);
    }
}
