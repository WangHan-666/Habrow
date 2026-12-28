#![cfg_attr(not(test), windows_subsystem = "windows")]

#[cfg(windows)]
mod filters;
#[cfg(windows)]
mod theme;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod web;

#[cfg(windows)]
fn main() {
    if let Err(error) = ui::run() {
        ui::error_box(&format!("Habrow cannot start: {error}"));
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Habrow runs on Windows only.");
}
