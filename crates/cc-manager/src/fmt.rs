//! Compact formatting of token counts and times.

use cc_manager_core::now;
use chrono::{Local, TimeZone};

/// `1234` → `1.2k`, `1234567` → `1.2M`.
pub fn tokens(n: u64) -> String {
    match n {
        0 => "-".into(),
        1..=999 => n.to_string(),
        1_000..=9_999 => format!("{:.1}k", n as f64 / 1e3),
        10_000..=999_999 => format!("{:.0}k", n as f64 / 1e3),
        1_000_000..=9_999_999 => format!("{:.2}M", n as f64 / 1e6),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

/// Time since a moment given in Unix seconds: `now`, `5m`, `2h`, `3d`.
pub fn ago(seconds: i64) -> String {
    match (now() - seconds).max(0) {
        0..=59 => "now".into(),
        s @ 60..=3599 => format!("{}m", s / 60),
        s @ 3600..=86_399 => format!("{}h", s / 3600),
        s => format!("{}d", s / 86_400),
    }
}

/// `just now`, `5m ago`.
pub fn since(seconds: i64) -> String {
    match ago(seconds).as_str() {
        "now" => "just now".into(),
        other => format!("{other} ago"),
    }
}

/// A reset time: `21:30` today, `Sat 09:00` later.
pub fn reset(seconds: i64) -> String {
    let Some(time) = Local.timestamp_opt(seconds, 0).single() else { return String::new() };
    if seconds - now() < 20 * 3600 {
        time.format("%H:%M").to_string()
    } else {
        time.format("%a %H:%M").to_string()
    }
}
