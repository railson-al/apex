// No console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod alerts;
mod commands;
mod labels;
mod lifecycle;
mod logging;
mod shell;
mod window;

fn main() {
    shell::run();
}
