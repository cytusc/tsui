pub mod api;
pub mod app;
pub mod cli;
pub mod config;
pub mod dns;
pub mod geo;
pub mod groups;
pub mod home;
#[cfg(target_os = "linux")]
mod host;
#[cfg(any(windows, target_os = "linux"))]
mod kernel;
#[cfg(any(windows, test))]
mod lab;
pub mod offline;
pub mod preview;
pub mod rules;
pub mod trace;
#[cfg(windows)]
pub mod tray;
#[cfg(any(target_os = "linux", test))]
pub mod tunaddr;
pub mod update;
#[cfg(windows)]
pub mod updater;
pub mod view;
pub mod web;

#[cfg(test)]
mod tests;
