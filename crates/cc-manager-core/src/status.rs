//! What a session is doing, from everything Claude Code tells about it.
//!
//! Claude Code writes `status` and, while it waits, `waitingFor` to its registry
//! entry. Seen with Claude Code 2.1.355:
//!
//! | on screen                         | `status`  | `waitingFor`        |
//! |-----------------------------------|-----------|---------------------|
//! | the prompt, nothing running       | `idle`    |                     |
//! | a turn, `!command`, `/compact`    | `busy`    |                     |
//! | "Do you want to proceed?" (a tool)| `waiting` | `permission prompt` |
//! | "Would you like to proceed?" (plan)| `waiting`| `permission prompt` |
//! | a question with choices           | `waiting` | `input needed`      |
//!
//! Before the first prompt of a new session (trust question, login) there is no
//! entry at all; the screen is the only source then, see [`read_screen`].

use serde::Serialize;

/// What a session is doing right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    /// The program runs but Claude Code has not reported yet.
    Starting,
    Working,
    Idle,
    /// Stopped until the user answers; the text says what it asks for.
    NeedsYou(String),
    Shell,
    /// The program exited with an error; the pane keeps its last output.
    Failed(Option<i32>),
    /// A status this version does not know: shown as Claude Code wrote it.
    Other(String),
}

/// How a phase is coloured; each front end maps it to its own colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Accent,
    Good,
    Warn,
    Bad,
    Quiet,
    Shell,
}

impl Phase {
    /// From the registry entry of a running session.
    pub fn from_report(status: Option<&str>, waiting_for: Option<&str>) -> Phase {
        let what = || {
            waiting_for
                .map(str::trim)
                .filter(|w| !w.is_empty())
                .unwrap_or("your answer")
                .to_string()
        };
        match status.map(str::trim).unwrap_or("") {
            "busy" => Phase::Working,
            "idle" => Phase::Idle,
            "waiting" => Phase::NeedsYou(what()),
            "shell" => Phase::Shell,
            // An entry without a status: the session runs, an older Claude Code.
            "" => Phase::Other("running".into()),
            other if waiting_for.is_some() => Phase::NeedsYou(format!("{other}: {}", what())),
            other => Phase::Other(other.to_string()),
        }
    }

    /// The one word scripts read; it stays what Claude Code calls the status.
    pub fn word(&self) -> &str {
        match self {
            Phase::Starting => "starting",
            Phase::Working => "busy",
            Phase::Idle => "idle",
            Phase::NeedsYou(_) => "waiting",
            Phase::Shell => "shell",
            Phase::Failed(_) => "failed",
            Phase::Other(text) => text,
        }
    }

    /// What a person reads.
    pub fn label(&self) -> String {
        match self {
            Phase::Starting => "starting".into(),
            Phase::Working => "working".into(),
            Phase::Idle => "idle".into(),
            Phase::NeedsYou(what) => format!("needs you · {what}"),
            Phase::Shell => "shell".into(),
            Phase::Failed(Some(code)) => format!("failed · exit {code}"),
            Phase::Failed(None) => "failed".into(),
            Phase::Other(text) => text.clone(),
        }
    }

    pub fn glyph(&self) -> &'static str {
        match self {
            Phase::Starting => "·",
            Phase::Working => "✻",
            Phase::Idle => "●",
            Phase::NeedsYou(_) => "◆",
            Phase::Shell => "!",
            Phase::Failed(_) => "✗",
            Phase::Other(_) => "○",
        }
    }

    pub fn tone(&self) -> Tone {
        match self {
            Phase::Starting => Tone::Quiet,
            Phase::Working => Tone::Accent,
            Phase::Idle => Tone::Good,
            Phase::NeedsYou(_) => Tone::Warn,
            Phase::Shell => Tone::Shell,
            Phase::Failed(_) => Tone::Bad,
            Phase::Other(_) => Tone::Warn,
        }
    }

    pub fn needs_you(&self) -> bool {
        matches!(self, Phase::NeedsYou(_))
    }

    pub fn working(&self) -> bool {
        matches!(self, Phase::Working | Phase::Shell)
    }
}

/// The permission mode of a session (Shift+Tab cycles it in Claude Code).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// Asks before every edit and command; Claude Code calls it manual.
    Manual,
    AcceptEdits,
    Plan,
    Auto,
    Bypass,
}

impl Mode {
    /// From the `permissionMode` of a transcript or the `--permission-mode` option.
    pub fn parse(text: &str) -> Option<Mode> {
        Some(match text.trim() {
            "default" | "manual" => Mode::Manual,
            "acceptEdits" => Mode::AcceptEdits,
            "plan" => Mode::Plan,
            "auto" => Mode::Auto,
            "bypassPermissions" => Mode::Bypass,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Mode::Manual => "manual",
            Mode::AcceptEdits => "accept edits",
            Mode::Plan => "plan",
            Mode::Auto => "auto",
            Mode::Bypass => "bypass",
        }
    }

    /// The mark Claude Code itself shows before the mode.
    pub fn glyph(self) -> &'static str {
        match self {
            Mode::Manual | Mode::Plan => "⏸",
            Mode::AcceptEdits | Mode::Auto | Mode::Bypass => "⏵⏵",
        }
    }
}

/// The last lines of a screen that hold text, newest first. A new session draws at
/// the top of an empty screen, so blank lines do not count.
fn last_lines(screen: &str, count: usize) -> Vec<&str> {
    screen
        .lines()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .take(count)
        .collect()
}

/// The permission mode Claude Code shows under its prompt. It is the truth: the
/// transcript learns of a change only with the next prompt. A dialog hides the line.
pub fn read_mode(screen: &str) -> Option<Mode> {
    last_lines(screen, 4).iter().find_map(|line| {
        let has = |needle: &str| line.contains(needle);
        if has("plan mode on") {
            Some(Mode::Plan)
        } else if has("auto mode on") {
            Some(Mode::Auto)
        } else if has("accept edits on") {
            Some(Mode::AcceptEdits)
        } else if has("bypass permissions on") {
            Some(Mode::Bypass)
        } else if has("manual mode on") {
            Some(Mode::Manual)
        } else {
            None
        }
    })
}

/// What the screen of a session asks for, when Claude Code's report does not say
/// it: the questions before a session exists, and which kind of approval is open.
pub fn read_screen(screen: &str) -> Option<&'static str> {
    let lines = last_lines(screen, 40);
    let has = |needle: &str| lines.iter().any(|l| l.contains(needle));
    if has("Trust this folder?") || has("Do you trust the files in this folder?") {
        Some("trust this folder")
    } else if has("Would you like to proceed?") {
        Some("plan approval")
    } else if has("Select login method") || has("Paste code here") {
        Some("login")
    } else if has("Choose the text style") || has("Let's get started") {
        Some("first-run setup")
    } else if has("Resume Session") || has("Resume session") {
        Some("pick a conversation")
    } else {
        None
    }
}

/// The choices of an open question, as `(key to press, text)`: the lines
/// `❯ 1. Yes` / `  2. No` Claude Code draws.
pub fn read_choices(screen: &str) -> Vec<(char, String)> {
    let mut out: Vec<(char, String)> = Vec::new();
    for line in last_lines(screen, 40) {
        let text = line
            .trim_start_matches([' ', '│', '❯', '>', '\u{a0}'])
            .trim_end();
        let mut chars = text.chars();
        let (Some(digit), Some('.'), Some(' ')) = (chars.next(), chars.next(), chars.next()) else {
            continue;
        };
        if digit.is_ascii_digit() && digit != '0' && !chars.as_str().trim().is_empty() {
            out.push((digit, chars.as_str().trim().to_string()));
        }
    }
    out.reverse();
    // A numbered list in the conversation above is not a question: the choices of
    // one count up from 1 without a gap.
    let start = out.iter().rposition(|(d, _)| *d == '1').unwrap_or(0);
    let mut out = out.split_off(start);
    let run = out
        .iter()
        .enumerate()
        .take_while(|(i, (d, _))| d.to_digit(10) == Some(*i as u32 + 1))
        .count();
    out.truncate(run);
    if out.len() < 2 {
        out.clear();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_map_to_phases() {
        let of = Phase::from_report;
        assert_eq!(of(Some("idle"), None), Phase::Idle);
        assert_eq!(of(Some("busy"), None), Phase::Working);
        assert_eq!(
            of(Some("waiting"), Some("permission prompt")),
            Phase::NeedsYou("permission prompt".into())
        );
        assert_eq!(
            of(Some("waiting"), Some("input needed")),
            Phase::NeedsYou("input needed".into())
        );
        assert_eq!(
            of(Some("waiting"), None),
            Phase::NeedsYou("your answer".into())
        );
        assert_eq!(of(Some("napping"), None), Phase::Other("napping".into()));
        assert_eq!(of(None, None), Phase::Other("running".into()));
        // The word scripts read stays Claude Code's own.
        assert_eq!(of(Some("waiting"), Some("x")).word(), "waiting");
        assert_eq!(of(Some("busy"), None).word(), "busy");
        assert_eq!(of(Some("napping"), None).word(), "napping");
    }

    #[test]
    fn modes_parse() {
        assert_eq!(Mode::parse("default"), Some(Mode::Manual));
        assert_eq!(Mode::parse("plan"), Some(Mode::Plan));
        assert_eq!(Mode::parse("acceptEdits"), Some(Mode::AcceptEdits));
        assert_eq!(Mode::parse("auto"), Some(Mode::Auto));
        assert_eq!(Mode::parse("bypassPermissions"), Some(Mode::Bypass));
        assert_eq!(Mode::parse("else"), None);
    }

    const PERMISSION: &str = "
 Bash command
 touch a.txt
 Do you want to proceed?
 ❯ 1. Yes
   2. Yes, and always allow access to /tmp/proj from this project
   3. Yes, and switch to auto mode · auto mode handles these prompts for you
   4. No
 tab to amend · ctrl+x r to report unwanted prompt · esc to cancel
";

    const PLAN: &str = "
  1. Write the file
  2. Check it
   Would you like to proceed?
   ❯ 1. Yes, and use auto mode
     2. Yes, manually approve edits
     3. Tell Claude what to change
        shift+tab to approve with this feedback
";

    #[test]
    fn screens_are_read() {
        assert_eq!(read_screen(PLAN), Some("plan approval"));
        assert_eq!(read_screen(PERMISSION), None);
        assert_eq!(
            read_screen(" Trust this folder?\n ❯ No, exit\n   Yes, I trust this folder\n"),
            Some("trust this folder")
        );
        assert_eq!(read_screen("❯ hello\n"), None);
        // A new session draws at the top of an otherwise empty screen.
        let top = format!(" Trust this folder?\n ❯ No, exit\n{}", "\n".repeat(60));
        assert_eq!(read_screen(&top), Some("trust this folder"));
    }

    #[test]
    fn mode_is_read_from_the_footer() {
        let screen =
            "❯ \n────\n  Session: 4% | Week: 5%\n  ⏸ plan mode on (shift+tab to cycle)\n\n";
        assert_eq!(read_mode(screen), Some(Mode::Plan));
        assert_eq!(
            read_mode("  ⏵⏵ auto mode on (shift+tab to cycle) · ← for agents\n"),
            Some(Mode::Auto)
        );
        assert_eq!(
            read_mode("  ⏵⏵ accept edits on (shift+tab to cycle)\n"),
            Some(Mode::AcceptEdits)
        );
        assert_eq!(read_mode("  ⏸ manual mode on\n"), Some(Mode::Manual));
        // The words further up, in the conversation, do not count.
        assert_eq!(read_mode("plan mode on\na\nb\nc\nd\ne\n"), None);
        assert_eq!(read_mode(PERMISSION), None);
    }

    #[test]
    fn choices_are_read() {
        let got = read_choices(PERMISSION);
        assert_eq!(got.len(), 4);
        assert_eq!(got[0], ('1', "Yes".to_string()));
        assert_eq!(got[3], ('4', "No".to_string()));
        // The numbered list of the plan above the question is left out.
        let got = read_choices(PLAN);
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].1, "Yes, and use auto mode");
        assert!(read_choices("❯ hello\n  1. only one\n").is_empty());
    }
}
