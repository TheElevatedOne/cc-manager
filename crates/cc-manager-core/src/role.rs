//! What being the manager gives a session.
//!
//! The manager is the session that runs the others. Claude Code reads `.claude/settings.local.json` in
//! the directory a session runs in, so that is where the manager's rights go: it may run `cc-manager`
//! without being asked, it is told how at every start and after every compaction, and starting a session
//! in a terminal or a tmux of its own is refused.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::config::{Config, State};

/// What the manager session is told, and what `cc-manager guide` prints.
pub const GUIDE: &str = "\
You are the manager session of CC Manager, the program that hosts this computer's Claude Code sessions.
Run the other sessions with `cc-manager`, and only with it:

  cc-manager list                     running sessions: state, name, model, tokens, directory.
                                      `needs you` means it waits for the user's answer
  cc-manager new <project>            start a session; it continues the project's last conversation
                                      when there is one. --fresh starts a new conversation
  cc-manager send <session> \"<text>\"  type a prompt into a session and send it
  cc-manager peek <session> -l 40     read the last lines of a session's screen
  cc-manager close <session>          end a session; its conversation stays on disk
  cc-manager rename <session> <name>  name a session: its tab, and the session in Claude Code
  cc-manager restart <session>        start a session again whose program failed
  cc-manager take-over <session>      move a session from a plain terminal into CC Manager
  cc-manager restore [<session>]      start the sessions again that nobody closed and that do not
                                      run: after a crash, a restart, a power cut. --list only shows
                                      them, --forget drops them
  cc-manager usage                    the 5-hour and weekly limits

<project> is a directory, or the name of a project Claude Code has been used in. <session> is a name
from `cc-manager list`. `cc-manager new --help` lists the other options (name, model, effort). A session
started without a model or effort gets the ones the user set in CC Manager: name them only when asked to.

Rules:
- Every session is hosted by CC Manager, so that the user can open it from the dashboard. Never open a
  terminal window or tab for one, and never start `claude` in a terminal or a tmux of your own.
- The user opens sessions in the dashboard; you do not attach to them.
- A directory Claude Code has not seen asks whether it is trusted before the session starts.
  `cc-manager peek` shows that prompt.
- A session that needs the user is answered by the user, in the dashboard. Tell them which one waits and
  for what; do not answer its permission prompts yourself.
- Close only the session you were asked to close.
";

/// The skill the manager session gets: the same commands, loaded when the user asks for a session.
pub const SKILL_NAME: &str = "cc-sessions";
/// Marks a skill file as written by CC Manager, so that it is only ever that one it replaces or removes.
const SKILL_MARK: &str =
    "<!-- Written by cc-manager for its manager session; it replaces this file. -->";

/// The text of the skill file.
pub fn skill() -> String {
    let commands = GUIDE
        .split_once("\n\n")
        .map_or(GUIDE, |(_, rest)| rest)
        .trim_end();
    format!(
        "---\nname: {SKILL_NAME}\ndescription: Start, list, check or close Claude Code sessions in CC Manager (cc-manager). \
         Use when the user asks to open or resume a project (\"open X\", \"start a session in X\"), to close one \
         (\"I'm done with X\"), which sessions are running or what one of them is doing, or to send a prompt to one.\n\
         ---\n{SKILL_MARK}\n\n# Sessions in CC Manager\n\n\
         CC Manager hosts this computer's Claude Code sessions. Run them with `cc-manager`, and only with it:\n\n{commands}\n"
    )
}

fn skill_file(dir: &Path) -> PathBuf {
    dir.join(".claude/skills").join(SKILL_NAME).join("SKILL.md")
}

/// Puts the skill into the manager's directory. A skill of that name that the user has for all
/// sessions wins over one in a directory, so then there is nothing to add; and a file here that
/// is not ours is left as it is.
fn add_skill(dir: &Path) -> Result<()> {
    let file = skill_file(dir);
    let own = crate::claude::claude_dir()
        .join("skills")
        .join(SKILL_NAME)
        .exists();
    let ours = |text: &str| text.contains(SKILL_MARK);
    match fs::read_to_string(&file) {
        Ok(text) if !ours(&text) => Ok(()),
        Ok(_) if own => remove_skill(dir),
        Ok(text) if text == skill() => Ok(()),
        _ if own => Ok(()),
        _ => {
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent)?;
            }
            Ok(fs::write(&file, skill())?)
        }
    }
}

/// Takes the skill out again, when it is the one written here.
fn remove_skill(dir: &Path) -> Result<()> {
    let file = skill_file(dir);
    if fs::read_to_string(&file).is_ok_and(|text| text.contains(SKILL_MARK)) {
        fs::remove_file(&file)?;
        // The directories made for it, as far as they are empty.
        for made in file.ancestors().skip(1).take(2) {
            if fs::remove_dir(made).is_err() {
                break;
            }
        }
    }
    Ok(())
}

/// What the manager is told when it tries to start a session some other way.
pub const REFUSAL: &str = "CC Manager: this is the manager session. Start sessions with \
`cc-manager new <project>` only, not in a terminal or a tmux of your own. `cc-manager guide` lists the commands.";

const TERMINALS: &[&str] = &[
    "kitty",
    "kitten",
    "foot",
    "footclient",
    "alacritty",
    "wezterm",
    "ghostty",
    "konsole",
    "gnome-terminal",
    "kgx",
    "ptyxis",
    "xterm",
    "xfce4-terminal",
    "tilix",
    "terminator",
];
/// Programs that start another program, on the desktop or in place.
const LAUNCHERS: &[&str] = &[
    "hyprctl",
    "swaymsg",
    "i3-msg",
    "niri",
    "uwsm",
    "systemd-run",
];
const WRAPPERS: &[&str] = &["env", "nohup", "setsid", "exec", "command"];
/// tmux commands that run or type something.
const TMUX_VERBS: &[&str] = &[
    "new-session",
    "new",
    "new-window",
    "neww",
    "split-window",
    "splitw",
    "respawn-pane",
    "respawnp",
    "respawn-window",
    "respawnw",
    "send-keys",
    "send",
];

fn base(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// The commands of a shell line: split at `;`, `|`, `&` and line ends that are not inside quotes.
fn simple_commands(line: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut start, mut quote) = (0, None);
    for (at, c) in line.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(open), c) if c == open => quote = None,
            (None, ';' | '|' | '&' | '\n') => {
                parts.push(&line[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(&line[start..]);
    parts
}

/// Whether a shell line starts a Claude session in a terminal or a tmux, past CC Manager.
pub fn starts_session_elsewhere(line: &str) -> bool {
    simple_commands(line).into_iter().any(|command| {
        // The program that is run, after assignments and wrappers such as `env` and `nohup`.
        let program = command
            .split_whitespace()
            .map(|word| base(word.trim_matches(['"', '\''])))
            .find(|word| !word.contains('=') && !word.starts_with('-') && !WRAPPERS.contains(word));
        let Some(program) = program else {
            return false;
        };
        // Every word of it, also those inside quotes: `kitty sh -c "cd x && claude"`.
        let words: Vec<&str> = command
            .split(|c: char| {
                c.is_whitespace()
                    || matches!(
                        c,
                        '"' | '\'' | '`' | ';' | '|' | '&' | '(' | ')' | '=' | ','
                    )
            })
            .filter(|word| !word.is_empty())
            .map(base)
            .collect();
        if !words.contains(&"claude") {
            return false;
        }
        let terminal = words.iter().any(|word| TERMINALS.contains(word));
        let tmux = words.contains(&"tmux") && words.iter().any(|word| TMUX_VERBS.contains(word));
        if TERMINALS.contains(&program) {
            true
        } else if program == "tmux" {
            tmux
        } else if LAUNCHERS.contains(&program) {
            terminal || tmux
        } else {
            false
        }
    })
}

/// Whether the session Claude Code runs a hook for is the manager.
pub fn is_manager(
    cfg: &Config,
    state: &State,
    session_id: Option<&str>,
    dir: Option<&Path>,
) -> bool {
    if session_id.is_some_and(|id| state.manager_session_id.as_deref() == Some(id)) {
        return true;
    }
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    match (dir, state.manager_dir(cfg)) {
        (Some(dir), Some(manager)) => real(dir) == real(&manager),
        _ => false,
    }
}

fn settings_file(dir: &Path) -> PathBuf {
    dir.join(".claude").join("settings.local.json")
}

/// How the manager calls this program: by name when it is on `PATH`, so that an update keeps working.
fn program(exe: &Path) -> String {
    let on_path = std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|dir| dir.join("cc-manager").is_file())
    });
    if on_path {
        "cc-manager".into()
    } else {
        exe.to_string_lossy().into_owned()
    }
}

fn our_rule(rule: &Value) -> bool {
    rule.as_str()
        .is_some_and(|rule| rule.starts_with("Bash(") && rule.ends_with("cc-manager *)"))
}

fn our_hook(hook: &Value) -> bool {
    hook["command"].as_str().is_some_and(|command| {
        command.contains("cc-manager")
            && (command.ends_with(" hook session-start") || command.ends_with(" hook pre-tool-use"))
    })
}

/// Takes what `add` put there out of the settings again, and nothing else.
fn remove(settings: &mut Value) {
    let Some(root) = settings.as_object_mut() else {
        return;
    };
    if let Some(permissions) = root.get_mut("permissions").and_then(Value::as_object_mut) {
        if let Some(allow) = permissions.get_mut("allow").and_then(Value::as_array_mut) {
            allow.retain(|rule| !our_rule(rule));
            if allow.is_empty() {
                permissions.remove("allow");
            }
        }
        if permissions.is_empty() {
            root.remove("permissions");
        }
    }
    if let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) {
        for event in ["SessionStart", "PreToolUse"] {
            let Some(groups) = hooks.get_mut(event).and_then(Value::as_array_mut) else {
                continue;
            };
            for group in groups.iter_mut() {
                if let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) {
                    list.retain(|hook| !our_hook(hook));
                }
            }
            groups.retain(|group| {
                group["hooks"]
                    .as_array()
                    .is_none_or(|list| !list.is_empty())
            });
            if groups.is_empty() {
                hooks.remove(event);
            }
        }
        if hooks.is_empty() {
            root.remove("hooks");
        }
    }
}

fn add(settings: &mut Value, program: &str, strict: bool) {
    remove(settings);
    let quoted = if program.contains(' ') {
        format!("'{program}'")
    } else {
        program.to_string()
    };
    // Settings of an unexpected shape are left as they are.
    let mut push = |section: &str, key: &str, item: Value| {
        let list = settings
            .as_object_mut()
            .and_then(|root| {
                root.entry(section)
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
            })
            .and_then(|section| {
                section
                    .entry(key)
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
            });
        if let Some(list) = list {
            list.push(item);
        }
    };
    push("permissions", "allow", json!(format!("Bash({program} *)")));
    push(
        "hooks",
        "SessionStart",
        json!({ "hooks": [{ "type": "command", "command": format!("{quoted} hook session-start") }] }),
    );
    if strict {
        push(
            "hooks",
            "PreToolUse",
            json!({
                "matcher": "Bash",
                "hooks": [{ "type": "command", "command": format!("{quoted} hook pre-tool-use") }],
            }),
        );
    }
}

fn edit(dir: &Path, change: impl Fn(&mut Value)) -> Result<()> {
    let file = settings_file(dir);
    let before: Value = match fs::read_to_string(&file) {
        Ok(text) if text.trim().is_empty() => json!({}),
        // A file that cannot be read as settings is the user's to repair, not ours to replace.
        Ok(text) => serde_json::from_str(&text)
            .with_context(|| format!("{} is not valid JSON", file.display()))?,
        Err(_) => json!({}),
    };
    if !before.is_object() {
        bail!("{} does not hold settings", file.display());
    }
    let mut after = before.clone();
    change(&mut after);
    if after == before {
        return Ok(());
    }
    if after.as_object().is_some_and(|root| root.is_empty()) {
        return Ok(fs::remove_file(&file)?);
    }
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&file, serde_json::to_string_pretty(&after)? + "\n")?;
    Ok(())
}

/// Gives the session that runs in `dir` the manager's rights.
pub fn grant(cfg: &Config, exe: &Path, dir: &Path) -> Result<()> {
    let program = program(exe);
    edit(dir, |settings| add(settings, &program, cfg.manager.strict))?;
    match cfg.manager.skill {
        true => add_skill(dir),
        false => remove_skill(dir),
    }
}

/// Takes the manager's rights away from `dir`.
pub fn revoke(dir: &Path) -> Result<()> {
    remove_skill(dir)?;
    if !settings_file(dir).exists() {
        return Ok(());
    }
    edit(dir, remove)
}

/// Makes the rights follow the manager: call it after the manager was chosen, moved or cleared, with the
/// directory it had `before`, and at start to bring an older choice up to date.
pub fn sync(cfg: &Config, exe: &Path, state: &State, before: Option<&Path>) -> Result<()> {
    let now = state.manager_dir(cfg);
    if let Some(old) = before
        && now.as_deref() != Some(old)
    {
        revoke(old)?;
    }
    match now {
        Some(dir) if cfg.manager.grant && dir.is_dir() => grant(cfg, exe, &dir),
        Some(dir) => revoke(&dir),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_in_a_terminal_or_tmux_is_refused() {
        for line in [
            "kitty @ --to unix:@kitty-ws1 launch --type=tab --cwd ~/workdir/rust/x claude -c",
            "kitty --detach sh -c 'cd ~/x && claude --continue'",
            "cd ~/x && nohup env FOO=1 foot -e /usr/bin/claude &",
            "tmux new-session -d -s work 'claude -c'",
            "tmux -L other send-keys -t work 'claude' Enter",
            "hyprctl dispatch exec \"kitty --hold claude\"",
            "kitten @ send-text --match id:3 'claude -c\\n'",
        ] {
            assert!(starts_session_elsewhere(line), "{line}");
        }
    }

    #[test]
    fn everything_else_is_left_alone() {
        for line in [
            "cc-manager new hyprhue -c",
            "cc-manager send claude-code-manager 'open kitty and run claude'",
            "pgrep -a kitty; pgrep -a claude",
            "kitty @ ls | jq '.[].tabs[].title' | grep -i claude",
            "kitty @ ls --match 'title:claude'",
            "tmux -L cc-manager list-panes -a | grep claude",
            "tmux -L claude-general send-keys -t claude-general Enter",
            "ls ~/.claude/projects && tmux ls",
            "claude --version && claude mcp list",
            "grep -rn 'kitty.*claude' ~/.claude/skills",
        ] {
            assert!(!starts_session_elsewhere(line), "{line}");
        }
    }

    #[test]
    fn the_rights_are_added_once_and_taken_back_whole() {
        let mut settings = json!({
            "permissions": { "allow": ["Bash(ls *)"], "deny": ["Read(.env)"] },
            "hooks": { "PreToolUse": [{ "matcher": "Edit", "hooks": [{ "type": "command", "command": "lint" }] }] },
            "env": { "A": "1" },
        });
        let theirs = settings.clone();
        add(&mut settings, "cc-manager", true);
        add(&mut settings, "/opt/cc manager/cc-manager", true);
        assert_eq!(
            settings["permissions"]["allow"],
            json!(["Bash(ls *)", "Bash(/opt/cc manager/cc-manager *)"])
        );
        assert_eq!(settings["hooks"]["PreToolUse"].as_array().unwrap().len(), 2);
        assert_eq!(
            settings["hooks"]["SessionStart"][0]["hooks"][0]["command"],
            "'/opt/cc manager/cc-manager' hook session-start"
        );
        remove(&mut settings);
        assert_eq!(settings, theirs);

        let mut empty = json!({});
        add(&mut empty, "cc-manager", false);
        assert!(empty["hooks"]["PreToolUse"].is_null());
        remove(&mut empty);
        assert_eq!(empty, json!({}));
    }

    #[test]
    fn the_rights_follow_the_manager() {
        let root = std::env::temp_dir().join(format!("cc-manager-role-{}", std::process::id()));
        let (old, new) = (root.join("old"), root.join("new"));
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        let cfg = Config::default();
        let exe = Path::new("/nowhere/cc-manager");
        let mut state = State {
            manager_cwd: Some(old.to_string_lossy().into_owned()),
            ..State::default()
        };
        sync(&cfg, exe, &state, None).unwrap();
        let text = fs::read_to_string(settings_file(&old)).unwrap();
        assert!(text.contains("hook session-start") && text.contains("cc-manager *)"));
        assert!(is_manager(&cfg, &state, None, Some(&old)));
        assert!(!is_manager(&cfg, &state, Some("other"), Some(&new)));

        state.manager_cwd = Some(new.to_string_lossy().into_owned());
        sync(&cfg, exe, &state, Some(&old)).unwrap();
        assert!(!settings_file(&old).exists());
        assert!(settings_file(&new).exists());

        state.manager_cwd = None;
        sync(&cfg, exe, &state, Some(&new)).unwrap();
        assert!(!settings_file(&new).exists());
        fs::remove_dir_all(&root).unwrap();
    }
}
