#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    flint_ssh_lib::ui_app::run();
}
