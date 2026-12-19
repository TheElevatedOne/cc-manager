//! Account usage limits (5-hour session and weekly).
//!
//! Sources, newest wins:
//! 1. the OAuth usage endpoint, with the token Claude Code keeps in `~/.claude/.credentials.json`
//!    (no API key, nothing billed);
//! 2. `~/.cache/claude-statusline/{session_pct,week_pct}`, written by a status line script
//!    as `<percent> <written unix time> <reset unix time>`.

use crate::{claude, config, now};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::{fs, time::Duration};

const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub struct Meter {
    pub percent: f64,
    /// Unix seconds when the window resets.
    pub resets_at: Option<i64>,
}

impl Meter {
    /// The percentage that counts now: a window that has reset is empty.
    pub fn current(&self) -> f64 {
        match self.resets_at {
            Some(reset) if reset <= now() => 0.0,
            _ => self.percent,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub five_hour: Option<Meter>,
    pub seven_day: Option<Meter>,
    /// Other limits the endpoint reports, e.g. `seven_day_opus`.
    pub other: Vec<(String, Meter)>,
    /// Unix seconds when the numbers were read.
    pub read_at: i64,
    /// `oauth` or `statusline`.
    pub source: String,
    /// Unix seconds of the last request to the endpoint, successful or not.
    pub attempted_at: i64,
    pub error: Option<String>,
}

fn parse_time(value: &serde_json::Value) -> Option<i64> {
    match value {
        serde_json::Value::Number(n) => n.as_i64(),
        serde_json::Value::String(s) => chrono::DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|t| t.timestamp()),
        _ => None,
    }
}

/// Ask the OAuth usage endpoint. The token is only read, never refreshed:
/// Claude Code owns the credentials file.
pub fn fetch_oauth() -> Result<Usage> {
    let path = claude::claude_dir().join(".credentials.json");
    let text = fs::read_to_string(&path).with_context(|| format!("{}", path.display()))?;
    let creds: serde_json::Value = serde_json::from_str(&text)?;
    let oauth = &creds["claudeAiOauth"];
    let token = oauth["accessToken"]
        .as_str()
        .ok_or_else(|| anyhow!("no OAuth token"))?;
    if oauth["expiresAt"]
        .as_i64()
        .is_some_and(|ms| ms / 1000 <= now())
    {
        bail!("OAuth token expired; it is renewed the next time Claude Code runs");
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();
    let body = agent
        .get(USAGE_URL)
        .header("Authorization", &format!("Bearer {token}"))
        .header("anthropic-beta", "oauth-2025-04-20")
        .header(
            "User-Agent",
            concat!("cc-manager/", env!("CARGO_PKG_VERSION")),
        )
        .call()?
        .body_mut()
        .read_to_string()?;
    let json: serde_json::Value = serde_json::from_str(&body)?;
    let mut usage = Usage {
        read_at: now(),
        source: "oauth".into(),
        ..Usage::default()
    };
    for (key, value) in json
        .as_object()
        .ok_or_else(|| anyhow!("unexpected response"))?
    {
        let Some(percent) = value.get("utilization").and_then(|v| v.as_f64()) else {
            continue;
        };
        let meter = Meter {
            percent,
            resets_at: value.get("resets_at").and_then(parse_time),
        };
        match key.as_str() {
            "five_hour" => usage.five_hour = Some(meter),
            "seven_day" => usage.seven_day = Some(meter),
            _ => usage.other.push((key.clone(), meter)),
        }
    }
    if usage.five_hour.is_none() && usage.seven_day.is_none() {
        bail!("no limits in the response");
    }
    Ok(usage)
}

/// Read the files a status line script caches.
pub fn from_statusline_cache() -> Option<Usage> {
    let dir = dirs::cache_dir()?.join("claude-statusline");
    let read = |name: &str| -> Option<(Meter, i64)> {
        let text = fs::read_to_string(dir.join(name)).ok()?;
        let mut parts = text.split_whitespace();
        let percent = parts.next()?.parse().ok()?;
        let written = parts.next()?.parse().ok()?;
        let resets_at = parts.next().and_then(|r| r.parse().ok());
        Some((Meter { percent, resets_at }, written))
    };
    let (session, week) = (read("session_pct"), read("week_pct"));
    let read_at = session
        .map(|s| s.1)
        .into_iter()
        .chain(week.map(|w| w.1))
        .max()?;
    Some(Usage {
        five_hour: session.map(|s| s.0),
        seven_day: week.map(|w| w.0),
        read_at,
        source: "statusline".into(),
        ..Usage::default()
    })
}

fn cache_file() -> std::path::PathBuf {
    config::cache_dir().join("usage.json")
}

fn load_cache() -> Option<Usage> {
    serde_json::from_str(&fs::read_to_string(cache_file()).ok()?).ok()
}

fn save_cache(usage: &Usage) {
    let _ = fs::create_dir_all(config::cache_dir());
    if let Ok(text) = serde_json::to_string(usage) {
        let _ = fs::write(cache_file(), text);
    }
}

/// The best known usage. Asks the endpoint only when nothing newer than
/// `usage_refresh_secs` is known (or `force`), and at most once per interval.
pub fn current(cfg: &config::Config, force: bool) -> Usage {
    let cached = load_cache();
    let statusline = from_statusline_cache();
    let attempted_at = cached.as_ref().map(|c| c.attempted_at).unwrap_or(0);
    let mut best = match (cached, statusline) {
        (Some(c), Some(s)) => {
            let other = c.other.clone();
            let mut best = if s.read_at > c.read_at { s } else { c };
            // The status line knows only the two main limits.
            if best.other.is_empty() {
                best.other = other;
            }
            best
        }
        (c, s) => c.or(s).unwrap_or_default(),
    };
    best.attempted_at = attempted_at;
    let interval = cfg.usage_refresh_secs.max(30) as i64;
    let stale = now() - best.read_at >= interval;
    let may_ask = force || now() - attempted_at >= interval;
    if cfg.oauth_usage && (force || stale) && may_ask {
        match fetch_oauth() {
            Ok(fresh) => best = fresh,
            Err(e) => best.error = Some(e.to_string()),
        }
        best.attempted_at = now();
        save_cache(&best);
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_that_has_reset_is_empty() {
        let past = Meter {
            percent: 80.0,
            resets_at: Some(now() - 10),
        };
        let future = Meter {
            percent: 80.0,
            resets_at: Some(now() + 10),
        };
        let unknown = Meter {
            percent: 80.0,
            resets_at: None,
        };
        assert_eq!(past.current(), 0.0);
        assert_eq!(future.current(), 80.0);
        assert_eq!(unknown.current(), 80.0);
    }

    #[test]
    fn reset_times_are_iso_or_unix() {
        assert_eq!(
            parse_time(&serde_json::json!("2026-01-01T00:00:00+00:00")),
            Some(1767225600)
        );
        assert_eq!(parse_time(&serde_json::json!(1767225600)), Some(1767225600));
        assert_eq!(parse_time(&serde_json::Value::Null), None);
    }
}
