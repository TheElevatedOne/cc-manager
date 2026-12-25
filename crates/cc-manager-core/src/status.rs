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
    /// It does not run, and is remembered until the user starts or forgets it.
    Stopped,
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
            Phase::Stopped => "stopped",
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
            Phase::Stopped => "not running".into(),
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
            Phase::Stopped | Phase::Other(_) => "○",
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
            Phase::Stopped => Tone::Quiet,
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

    pub const ALL: [Mode; 5] = [
        Mode::Manual,
        Mode::AcceptEdits,
        Mode::Plan,
        Mode::Auto,
        Mode::Bypass,
    ];

    /// From the way the manager writes a mode, `bypass` or `accept-edits`, and
    /// from Claude Code's own names for it.
    pub fn named(text: &str) -> Option<Mode> {
        let wanted = text.trim().to_lowercase().replace(['-', '_'], " ");
        Mode::parse(text.trim()).or_else(|| Mode::ALL.into_iter().find(|m| m.label() == wanted))
    }

    /// The options that start Claude Code in this mode.
    pub fn args(self) -> Vec<String> {
        let mode = match self {
            Mode::Bypass => return vec!["--dangerously-skip-permissions".into()],
            Mode::Manual => "manual",
            Mode::AcceptEdits => "acceptEdits",
            Mode::Plan => "plan",
            Mode::Auto => "auto",
        };
        vec!["--permission-mode".into(), mode.into()]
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
    } else if has("running in Bypass Permissions mode") && has("Yes, I accept") {
        // Asked once, before the first session in that mode.
        Some("accept bypass mode")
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

/// One answer to an open question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub text: String,
    /// The keys (tmux names) that give this answer.
    pub keys: Vec<String>,
    /// The one the pointer is on.
    pub current: bool,
}

/// A question a session has open, read from its screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub title: String,
    /// The lines above the question: what it is about (the command, the plan).
    pub context: Vec<String>,
    pub choices: Vec<Choice>,
}

/// The question on the screen of a session and its answers, when Claude Code
/// shows one of its lists: numbered (`❯ 1. Yes` / `  2. No`, answered with the
/// digit) or plain (`❯ No, exit` / `  Yes, I trust this folder`, answered by
/// moving the pointer and Enter).
pub fn read_question(screen: &str) -> Option<Question> {
    // Oldest first, without the blank lines and the frame of a dialog.
    let mut lines: Vec<&str> = last_lines(screen, 40);
    lines.reverse();
    let clean = |line: &str| {
        line.trim_matches(|c: char| c.is_whitespace() || c == '│')
            .to_string()
    };
    let numbered = |line: &str| -> Option<(u32, bool, String)> {
        let text = clean(line);
        let pointed = text.starts_with('❯') || text.starts_with('>');
        let text = text.trim_start_matches(['❯', '>']).trim_start();
        let (digits, rest) = text.split_once(". ")?;
        let number: u32 = digits.parse().ok().filter(|n| (1..=9).contains(n))?;
        (!rest.trim().is_empty()).then(|| (number, pointed, rest.trim().to_string()))
    };
    // The last run of lines numbered 1, 2, 3 ...; the texts between them belong
    // to the answer above (a description under an answer).
    let start = lines
        .iter()
        .rposition(|l| numbered(l).is_some_and(|n| n.0 == 1));
    let (first, choices) = match start {
        Some(start) => {
            let mut choices = Vec::new();
            for line in &lines[start..] {
                match numbered(line) {
                    Some((n, pointed, text)) if n as usize == choices.len() + 1 => {
                        choices.push(Choice {
                            text,
                            keys: vec![n.to_string()],
                            current: pointed,
                        })
                    }
                    Some(_) => break,
                    None => {}
                }
            }
            (start, choices)
        }
        None => {
            // A plain list: the lines above "enter to confirm", one with the pointer.
            let hint = lines
                .iter()
                .rposition(|l| l.to_lowercase().contains("enter to confirm"))?;
            let pointer = lines[..hint]
                .iter()
                .rposition(|l| clean(l).starts_with('❯'))?;
            // The other answers stand in the column of the pointed one.
            let column = |line: &str| {
                let text = line.replace('❯', " ");
                text.chars().position(|c| !c.is_whitespace() && c != '│')
            };
            let wanted = column(lines[pointer]);
            let mut first = pointer;
            while first > 0 && column(lines[first - 1]) == wanted && pointer - first < 8 {
                first -= 1;
            }
            let hint = (pointer + 1..hint)
                .find(|i| column(lines[*i]) != wanted)
                .unwrap_or(hint);
            let at = (pointer - first) as isize;
            let choices = lines[first..hint]
                .iter()
                .enumerate()
                .map(|(i, line)| {
                    let steps = i as isize - at;
                    let step = if steps < 0 { "Up" } else { "Down" };
                    let mut keys = vec![step.to_string(); steps.unsigned_abs()];
                    keys.push("Enter".into());
                    Choice {
                        text: clean(line).trim_start_matches('❯').trim().to_string(),
                        keys,
                        current: i as isize == at,
                    }
                })
                .collect();
            (first, choices)
        }
    };
    if choices.len() < 2 {
        return None;
    }
    let title_at = (first.saturating_sub(6)..first)
        .rev()
        .find(|i| clean(lines[*i]).ends_with('?'));
    let title = title_at.map_or_else(|| "Choose".to_string(), |i| clean(lines[i]));
    // Rules and frames say nothing.
    let drawn = |line: &str| line.chars().all(|c| !c.is_alphanumeric());
    let above = title_at.unwrap_or(first);
    let context = lines[above.saturating_sub(10)..above]
        .iter()
        .filter(|l| !drawn(l))
        .map(|l| clean(l))
        .collect();
    Some(Question {
        title,
        context,
        choices,
    })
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
        assert_eq!(
            read_screen(
                "  WARNING: Claude Code running in Bypass Permissions mode\n  ❯ No, exit\n    Yes, I accept\n"
            ),
            Some("accept bypass mode")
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
    fn questions_are_read() {
        let got = read_question(PERMISSION).unwrap();
        assert_eq!(got.title, "Do you want to proceed?");
        assert_eq!(got.context, ["Bash command", "touch a.txt"]);
        assert_eq!(got.choices.len(), 4);
        assert_eq!(got.choices[0].text, "Yes");
        assert!(got.choices[0].current && !got.choices[3].current);
        assert_eq!(got.choices[3].keys, ["4"]);
        // The numbered list of the plan above the question is left out.
        let got = read_question(PLAN).unwrap();
        assert_eq!(got.title, "Would you like to proceed?");
        assert_eq!(got.choices.len(), 3);
        assert_eq!(got.choices[0].text, "Yes, and use auto mode");
        // An answer can have a description under it.
        let ask = "  Tea or coffee?\n  ❯ 1. Tea\n       Hot\n    2. Coffee\n       Black\n    3. Type something else\n  ↑/↓ to navigate\n";
        let got = read_question(ask).unwrap();
        assert_eq!(got.title, "Tea or coffee?");
        assert_eq!(got.choices.len(), 3);
        assert!(read_question("❯ hello\n  1. only one\n").is_none());
        assert!(read_question("❯ hello\n").is_none());
    }

    #[test]
    fn plain_lists_are_answered_with_the_pointer() {
        let trust = " Trust this folder?\n /tmp/x\n Files here can run code without asking. Learn more\n ❯ No, exit\n   Yes, I trust this folder\n enter to confirm · esc to cancel\n";
        let got = read_question(trust).unwrap();
        assert_eq!(got.choices.len(), 2);
        assert_eq!(got.choices[0].text, "No, exit");
        assert_eq!(got.choices[0].keys, ["Enter"]);
        assert_eq!(got.choices[1].text, "Yes, I trust this folder");
        assert_eq!(got.choices[1].keys, ["Down", "Enter"]);
    }
}
