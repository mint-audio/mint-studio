//! `mint`: Mint Studio's registry commands from a shell (docs/control.md, The `mint` CLI). Every subcommand is a fixed
//! mapping onto registry commands; they run in the app when one answers on the control channel, else in this process.

mod cli;
mod human;
mod resolve;
mod session;
mod subcommands;

use std::ffi::OsString;
use std::process::ExitCode;

use clap::Parser;

fn main() -> ExitCode {
    // The stem splitter re-runs this executable as its benchmark worker.
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Some(code) = mint_studio_stems::worker::run(&args) {
        return code;
    }
    let cli = cli::Cli::parse();
    ExitCode::from(subcommands::run(cli))
}
