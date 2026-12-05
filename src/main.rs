mod cli;
mod extract;
mod probe;

use std::env;
use std::io;
use std::process;

fn main() {
    let mut stdout = io::stdout();
    let mut stderr = io::stderr();

    let action = match cli::parse_args(env::args_os().skip(1)) {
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
