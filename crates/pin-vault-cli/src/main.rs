mod cli;
mod commands;
mod gui_lookup;
mod io_seams;

use std::process::ExitCode as StdExitCode;

use cli::{parse_args, usage_text, CliError};
use commands::dispatch;

fn run() -> Result<(), CliError> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = parse_args(&args)?;
    dispatch(cmd)
}

fn main() -> StdExitCode {
    match run() {
        Ok(()) => StdExitCode::SUCCESS,
        Err(err) => {
            if !err.message.is_empty() {
                eprintln!("✗ {}", err.message);
            }
            if err.show_usage {
                eprint!("{}", usage_text());
            }
            StdExitCode::from(err.code.as_i32() as u8)
        }
    }
}
