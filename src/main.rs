#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod document;
mod labels;
mod layout;
mod output;
mod printer;
mod render;
#[cfg(test)]
mod tests;
mod worker;

fn main() {
    pulse_ui::run("Print", |_, shell| app::Print::new(shell));
}
