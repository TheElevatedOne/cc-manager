//! Core of CC Manager: everything that is not drawing or argument parsing.

pub mod bar;
pub mod claude;
pub mod config;
pub mod keys;
pub mod notify;
pub mod ops;
pub mod projects;
pub mod recovery;
pub mod relay;
pub mod role;
pub mod screen;
pub mod sessions;
pub mod status;
pub mod tmux;
pub mod usage;

/// Current time as Unix seconds.
pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
