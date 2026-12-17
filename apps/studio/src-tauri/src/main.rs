#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::OsString;
use std::process::ExitCode;

fn main() -> ExitCode {
    // The stem splitter re-runs this executable as its worker; those runs never open a window.
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Some(code) = mint_studio_stems::worker::run(&args) {
        return code;
    }
    mint_studio_app_lib::run();
    ExitCode::SUCCESS
}
