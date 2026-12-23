//! Account usage limits: the 5-hour session, the week, and the limits a plan has
//! for single models (the Fable models, for one).
//!
//! Sources:
//! 1. the OAuth usage endpoint, with the token Claude Code keeps in `~/.claude/.credentials.json`
//!    (no API key, nothing billed). Only it knows the limits of single models;
//! 2. `~/.cache/claude-statusline/{session_pct,week_pct}`, written by a status line script
//!    as `<percent> <written unix time> <reset unix time>`. For session and week the newer
//!    of the two sources is shown.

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

/// A limit for a part of the plan: one model family, or one product.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Scoped {
    /// What it is for, as the endpoint names it: `fable`, `opus`.
    pub key: String,
    /// The name to show: `Fable`.
    pub name: String,
    /// `weekly` or `session`: the window it is counted over.
    pub group: String,
    #[serde(flatten)]
    pub meter: Meter,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub five_hour: Option<Meter>,
    pub seven_day: Option<Meter>,
    /// The limits of single models, when the plan has them: the weekly limit of
    /// the Fable models, of Opus, ... Only the endpoint reports them.
    pub scoped: Vec<Scoped>,
    /// Unix seconds when session and week were read.
    pub read_at: i64,
    /// Where session and week come from: `oauth` or `statusline`.
    pub source: String,
    /// Unix seconds when the endpoint last answered.
    pub oauth_read_at: i64,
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
    // On macOS Claude Code keeps them in the Keychain; the file is there on Linux.
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) => crate::sys::keychain_credentials()
            .ok_or(error)
            .with_context(|| format!("{}", path.display()))?,
    };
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
    parse(&serde_json::from_str(&body)?)
}

/// `seven_day_oauth_apps` → `Oauth apps`.
fn title(key: &str) -> String {
    let text = key.replace('_', " ");
    let mut letters = text.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => text,
    }
}

/// Read what the endpoint answered. It has said the same thing in two shapes: one
/// key per limit (`five_hour`, `seven_day`, `seven_day_opus`, each with a
/// `utilization`), and a list `limits` whose entries say which model they are for.
fn parse(json: &serde_json::Value) -> Result<Usage> {
    let mut usage = Usage {
        read_at: now(),
        oauth_read_at: now(),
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
            other => {
                let (scope, group) = match other.strip_prefix("seven_day_") {
                    Some(scope) => (scope, "weekly"),
                    None => (other, ""),
                };
                usage.scoped.push(Scoped {
                    key: scope.into(),
                    name: title(scope),
                    group: group.into(),
                    meter,
                });
            }
        }
    }
    for limit in json["limits"].as_array().into_iter().flatten() {
        // The whole number is what Claude Code shows.
        let Some(percent) = ["percent", "percent_precise"]
            .iter()
            .find_map(|field| limit[*field].as_f64())
        else {
            continue;
        };
        let meter = Meter {
            percent,
            resets_at: limit.get("resets_at").and_then(parse_time),
        };
        let scope = &limit["scope"];
        if scope.is_null() {
            // The limits of the whole plan, in case the old keys are gone one day.
            match limit["kind"].as_str() {
                Some("session") if usage.five_hour.is_none() => usage.five_hour = Some(meter),
                Some("weekly_all") if usage.seven_day.is_none() => usage.seven_day = Some(meter),
                _ => {}
            }
            continue;
        }
        let name = [
            &scope["model"]["display_name"],
            &scope["surface"]["display_name"],
            &scope["surface"],
            &limit["scope_key"],
        ]
        .into_iter()
        .find_map(|v| v.as_str().filter(|text| !text.trim().is_empty()));
        let Some(name) = name else { continue };
        let key = limit["scope_key"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| name.to_lowercase().replace(' ', "_"));
        // The list is the newer word on a limit an old key may name too.
        usage.scoped.retain(|known| known.key != key);
        usage.scoped.push(Scoped {
            key,
            name: name.to_string(),
            group: limit["group"].as_str().unwrap_or("").to_string(),
            meter,
        });
    }
    if usage.five_hour.is_none() && usage.seven_day.is_none() {
        bail!("no limits in the response");
    }
    Ok(usage)
}

/// Read the files a status line script caches.
pub fn from_statusline_cache() -> Option<Usage> {
    let dir = config::cache_home().join("claude-statusline");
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

/// Whether the endpoint is asked now: when what it said is older than the interval,
/// and at most once per interval. The status line cache does not count here: it is
/// fresh all the time and knows nothing of the limits of single models.
fn asks(now: i64, read_at: i64, attempted_at: i64, interval: i64, force: bool) -> bool {
    force || (now - read_at >= interval && now - attempted_at >= interval)
}

/// Session and week from the status line cache where that is newer.
fn merge(mut known: Usage, statusline: Option<Usage>) -> Usage {
    if let Some(statusline) = statusline.filter(|s| s.read_at > known.read_at) {
        known.five_hour = statusline.five_hour.or(known.five_hour);
        known.seven_day = statusline.seven_day.or(known.seven_day);
        known.read_at = statusline.read_at;
        known.source = statusline.source;
    }
    known
}

/// What is known without asking anybody: the last answer of the endpoint, with
/// session and week from the status line cache where that is newer. Never waits.
pub fn known() -> Usage {
    merge(load_cache().unwrap_or_default(), from_statusline_cache())
}

/// The best known usage. Asks the endpoint only when what it said is older than
/// `usage_refresh_secs` (or `force`), and at most once per interval.
pub fn current(cfg: &config::Config, force: bool) -> Usage {
    // The file holds what the endpoint said last, and when it was asked.
    let mut known = load_cache().unwrap_or_default();
    let interval = cfg.usage_refresh_secs.max(30) as i64;
    if cfg.oauth_usage
        && asks(
            now(),
            known.oauth_read_at,
            known.attempted_at,
            interval,
            force,
        )
    {
        // Said before the answer is there: nobody else asks meanwhile.
        known.attempted_at = now();
        save_cache(&known);
        match fetch_oauth() {
            Ok(fresh) => known = fresh,
            Err(e) => known.error = Some(e.to_string()),
        }
        known.attempted_at = now();
        save_cache(&known);
    }
    merge(known, from_statusline_cache())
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

    /// What the endpoint answered on 2026-12-23 for a plan with a weekly limit for
    /// the Fable models, without the parts that are not read.
    fn answer() -> serde_json::Value {
        serde_json::json!({
            "five_hour": {"utilization": 39.0, "utilization_precise": 38.6,
                "resets_at": "2099-12-23T12:00:00+00:00", "limit_dollars": null},
            "seven_day": {"utilization": 32.0, "resets_at": "2099-12-26T07:00:00+00:00"},
            "seven_day_opus": null,
            "seven_day_sonnet": null,
            "seven_day_omelette": null,
            "extra_usage": {"is_enabled": false, "utilization": null, "monthly_limit": null},
            "limits": [
                {"kind": "session", "group": "session", "percent": 39, "scope": null,
                    "resets_at": "2099-12-23T12:00:00+00:00", "percent_precise": 38.6},
                {"kind": "weekly_all", "group": "weekly", "percent": 32, "scope": null,
                    "resets_at": "2099-12-26T07:00:00+00:00"},
                {"kind": "weekly_scoped", "group": "weekly", "percent": 63, "severity": "normal",
                    "resets_at": "2099-12-26T07:00:00+00:00",
                    "scope": {"model": {"id": null, "display_name": "Fable"}, "surface": null},
                    "is_active": true, "percent_precise": 62.9, "scope_key": "fable"}
            ],
            "meter": {"show_from": 70.0, "warning": 75.0, "critical": 90.0}
        })
    }

    #[test]
    fn the_limit_of_a_model_is_read_from_the_list() {
        let usage = parse(&answer()).unwrap();
        assert_eq!(usage.five_hour.unwrap().percent, 39.0);
        assert_eq!(usage.seven_day.unwrap().percent, 32.0);
        assert_eq!(usage.scoped.len(), 1);
        let fable = &usage.scoped[0];
        assert_eq!(
            (fable.key.as_str(), fable.name.as_str()),
            ("fable", "Fable")
        );
        assert_eq!(fable.group, "weekly");
        assert_eq!(fable.meter.percent, 63.0);
        assert_eq!(fable.meter.resets_at, usage.seven_day.unwrap().resets_at);
        assert_eq!(usage.source, "oauth");
        assert!(usage.oauth_read_at > 0);
        // It goes to the cache file and comes back as it was.
        let text = serde_json::to_string(&usage).unwrap();
        assert!(text.contains(r#""name":"Fable","group":"weekly","percent":63.0"#));
        let back: Usage = serde_json::from_str(&text).unwrap();
        assert_eq!(back.scoped, usage.scoped);
        // A cache file written before there were such limits still loads.
        let old: Usage =
            serde_json::from_str(r#"{"five_hour":{"percent":1.0,"resets_at":null},"other":[]}"#)
                .unwrap();
        assert!(old.scoped.is_empty() && old.oauth_read_at == 0);
    }

    #[test]
    fn the_old_keys_and_the_list_alone_are_read_too() {
        // A plan with a weekly limit for one model, said the old way.
        let old = serde_json::json!({
            "five_hour": {"utilization": 10.0, "resets_at": 1767225600},
            "seven_day": {"utilization": 20.0, "resets_at": null},
            "seven_day_opus": {"utilization": 55.0, "resets_at": null},
            "seven_day_oauth_apps": {"utilization": 5.0, "resets_at": null},
        });
        let usage = parse(&old).unwrap();
        let names: Vec<&str> = usage.scoped.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Oauth apps", "Opus"]);
        assert!(usage.scoped.iter().all(|s| s.group == "weekly"));
        // Both ways at once: the list wins, and nothing is there twice.
        let mut both = old.clone();
        both["limits"] = serde_json::json!([{"kind": "weekly_scoped", "group": "weekly",
            "percent": 60, "scope": {"model": {"display_name": "Opus"}}, "scope_key": "opus"}]);
        let usage = parse(&both).unwrap();
        let opus: Vec<&Scoped> = usage.scoped.iter().filter(|s| s.key == "opus").collect();
        assert_eq!(opus.len(), 1);
        assert_eq!(opus[0].meter.percent, 60.0);
        // Only the list: session and week come from it.
        let mut list = answer();
        for key in ["five_hour", "seven_day"] {
            list.as_object_mut().unwrap().remove(key);
        }
        let usage = parse(&list).unwrap();
        assert_eq!(usage.five_hour.unwrap().percent, 39.0);
        assert_eq!(usage.seven_day.unwrap().percent, 32.0);
        assert_eq!(usage.scoped.len(), 1);
        // Neither: that is no answer.
        assert!(parse(&serde_json::json!({"limits": []})).is_err());
    }

    #[test]
    fn the_endpoint_is_asked_on_its_own_clock() {
        // What it said is five minutes old: ask, whatever the status line knows.
        assert!(asks(1000, 700, 700, 300, false));
        assert!(!asks(1000, 701, 701, 300, false));
        // It failed a minute ago: wait for the interval to pass.
        assert!(!asks(1000, 0, 940, 300, false));
        assert!(asks(1000, 0, 700, 300, false));
        // On demand, always.
        assert!(asks(1000, 999, 999, 300, true));
        // Session and week come from the newer source; the model limits stay.
        let mut known = parse(&answer()).unwrap();
        known.read_at = 500;
        let newer = Usage {
            five_hour: Some(Meter {
                percent: 44.0,
                resets_at: None,
            }),
            read_at: 900,
            source: "statusline".into(),
            ..Usage::default()
        };
        let merged = merge(known.clone(), Some(newer.clone()));
        assert_eq!(merged.five_hour.unwrap().percent, 44.0);
        assert_eq!(merged.seven_day.unwrap().percent, 32.0);
        assert_eq!(
            (merged.source.as_str(), merged.read_at),
            ("statusline", 900)
        );
        assert_eq!(merged.scoped.len(), 1);
        assert_eq!(merged.oauth_read_at, known.oauth_read_at);
        // An older status line changes nothing.
        let older = Usage {
            read_at: 100,
            ..newer
        };
        assert_eq!(merge(known, Some(older)).source, "oauth");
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
