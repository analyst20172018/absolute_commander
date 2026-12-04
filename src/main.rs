#![windows_subsystem = "windows"]

mod activity;
mod catalog;
mod desktop;
mod shell;
mod transfer;
mod volume;
mod winui;

fn main() {
    if let Err(error) = desktop::run() {
        desktop::startup_error(&error);
    }
}
