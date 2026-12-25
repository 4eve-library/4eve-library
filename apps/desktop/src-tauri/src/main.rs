// No console window for the installed app on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    four_eve_desktop::run();
}
