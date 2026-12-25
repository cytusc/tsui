#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    match tsubasa_tui::cli::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            tsubasa_tui::tray::show_startup_error(&error);
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("TSUI desktop launcher requires Windows.");
    std::process::ExitCode::FAILURE
}
