//! What differs between the systems CC Manager runs on: how to look at another
//! process, how to tell one start of the computer from the next, how to show a
//! notification, and where Claude Code keeps the token of the account.
//!
//! Linux (also under WSL) reads `/proc`. macOS has no `/proc`: the kernel is asked
//! with `sysctl`, and the programs every Mac has (`osascript`, `security`) do the rest.

use std::process::{Command, Stdio};

/// Whether this is macOS; everything else is treated as Linux.
pub const MAC: bool = cfg!(target_os = "macos");

/// The user's number, as in `/tmp/tmux-<uid>`.
pub fn uid() -> u32 {
    unsafe { libc::getuid() }
}

/// Whether a process is there. One that belongs to somebody else counts too.
pub fn alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    if pid <= 0 {
        return false;
    }
    let asked = unsafe { libc::kill(pid, 0) };
    if asked != 0 {
        return std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
    }
    // One that has ended keeps its number until the process that started it has asked
    // for its status, which some never do.
    !stat(pid as u32).is_some_and(|stat| ended(&stat))
}

/// What `/proc/<pid>/stat` says after the name of the program: the state, the parent...
fn stat(pid: u32) -> Option<Vec<String>> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name, in brackets, can hold spaces and brackets itself.
    let rest = &stat[stat.rfind(')')? + 1..];
    Some(rest.split_whitespace().map(str::to_string).collect())
}

fn ended(stat: &[String]) -> bool {
    matches!(stat.first().map(String::as_str), Some("Z" | "X"))
}

/// Whether the process with this number is still the one that wrote `recorded`, the start
/// time Claude Code keeps in its registry: a number is given to another process later.
pub fn same_process(pid: u32, recorded: Option<&str>) -> bool {
    match (start_time(pid), recorded) {
        (Some(start), Some(recorded)) => start == recorded,
        // No start time to compare with: a process that is there is taken for it.
        (Some(_), None) => true,
        (None, _) => !cfg!(target_os = "linux") && alive(pid),
    }
}

/// Start time of a process as Claude Code writes it down: field 22 of `/proc/<pid>/stat`.
#[cfg(target_os = "linux")]
fn start_time(pid: u32) -> Option<String> {
    let stat = stat(pid).filter(|stat| !ended(stat))?;
    stat.get(19).cloned()
}

#[cfg(not(target_os = "linux"))]
fn start_time(_pid: u32) -> Option<String> {
    None
}

/// The process that started this one, such as the shell of the terminal it was typed
/// in. None when that has ended: the system's first process takes over what it leaves.
#[cfg(not(target_os = "macos"))]
pub fn parent(pid: u32) -> Option<u32> {
    let parent = stat(pid)?.get(1)?.parse().ok()?;
    // With systemd it is the one of the user, under WSL a further `init`.
    let name = std::fs::read_to_string(format!("/proc/{parent}/comm")).unwrap_or_default();
    let first = parent <= 1 || name.starts_with("systemd") || name.starts_with("init");
    (!first).then_some(parent)
}

#[cfg(target_os = "macos")]
pub fn parent(pid: u32) -> Option<u32> {
    let out = output("ps", &["-o", "ppid=", "-p", &pid.to_string()])?;
    out.trim().parse().ok().filter(|parent| *parent > 1)
}

/// The command line of a process, word by word; empty when it cannot be read.
pub fn process_args(pid: u32) -> Vec<String> {
    process(pid).map(|(args, _)| args).unwrap_or_default()
}

/// The environment of a process as `KEY=value` entries.
pub fn process_env(pid: u32) -> Option<Vec<String>> {
    process(pid).map(|(_, env)| env)
}

#[cfg(not(target_os = "macos"))]
fn words(raw: &[u8]) -> Vec<String> {
    raw.split(|byte| *byte == 0)
        .filter(|word| !word.is_empty())
        .map(|word| String::from_utf8_lossy(word).into_owned())
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn process(pid: u32) -> Option<(Vec<String>, Vec<String>)> {
    let args = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let args = args
        .strip_suffix(&[0])
        .unwrap_or(&args)
        .split(|byte| *byte == 0)
        .map(|word| String::from_utf8_lossy(word).into_owned())
        .collect();
    let env = std::fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
    Some((args, words(&env)))
}

/// `sysctl kern.procargs2`: what `ps` itself reads.
#[cfg(target_os = "macos")]
fn process(pid: u32) -> Option<(Vec<String>, Vec<String>)> {
    let pid = libc::c_int::try_from(pid).ok()?;
    let mut max: libc::c_int = 0;
    let mut size = std::mem::size_of::<libc::c_int>();
    let mut name = [libc::CTL_KERN, libc::KERN_ARGMAX];
    let asked = unsafe {
        libc::sysctl(
            name.as_mut_ptr(),
            2,
            (&mut max as *mut libc::c_int).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if asked != 0 || max <= 0 {
        return None;
    }
    let mut buffer = vec![0u8; max as usize];
    let mut size = buffer.len();
    let mut name = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let asked = unsafe {
        libc::sysctl(
            name.as_mut_ptr(),
            3,
            buffer.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if asked != 0 {
        return None;
    }
    buffer.truncate(size);
    procargs(&buffer)
}

/// Take `kern.procargs2` apart: the number of arguments, the path of the program, padding,
/// the arguments, then the environment, every string ended by a zero byte.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn procargs(raw: &[u8]) -> Option<(Vec<String>, Vec<String>)> {
    let count = i32::from_ne_bytes(raw.get(..4)?.try_into().ok()?);
    let count = usize::try_from(count).ok()?;
    let rest = &raw[4..];
    let path_end = rest.iter().position(|byte| *byte == 0)?;
    let rest = &rest[path_end..];
    let start = rest.iter().position(|byte| *byte != 0)?;
    let mut strings = rest[start..]
        .split(|byte| *byte == 0)
        .map(|word| String::from_utf8_lossy(word).into_owned());
    let args: Vec<String> = strings.by_ref().take(count).collect();
    if args.len() < count {
        return None;
    }
    // The environment ends at the first empty string; what follows is not for us.
    let env = strings.take_while(|entry| !entry.is_empty()).collect();
    Some((args, env))
}

fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Something that is new with every start of the computer; empty when unknown.
pub fn boot_id() -> String {
    if MAC {
        // `{ sec = 1766480000, usec = 123456 } Tue Dec 23 08:53:20 2026`
        output("sysctl", &["-n", "kern.boottime"]).unwrap_or_default()
    } else {
        std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .map(|id| id.trim().to_string())
            .unwrap_or_default()
    }
}

/// How much a notification matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    Low,
    Normal,
}

/// The command that shows a notification on the desktop. `tag` names what it is about: a
/// newer notification with the same tag takes the place of the older one where the
/// desktop can do that.
pub fn notification(title: &str, body: &str, icon: &str, urgency: Urgency, tag: &str) -> Command {
    if MAC {
        let mut command = Command::new("osascript");
        command.args(["-e", &apple_script(title, body)]);
        return command;
    }
    let urgency = match urgency {
        Urgency::Low => "low",
        Urgency::Normal => "normal",
    };
    let mut command = Command::new("notify-send");
    command
        .args(["-a", "CC Manager", "-i", icon, "-u", urgency])
        .args([
            "-h",
            &format!("string:x-canonical-private-synchronous:{tag}"),
        ])
        .args(["-h", &format!("string:x-dunst-stack-tag:{tag}")])
        .args(["--", title, body]);
    command
}

/// `display notification "body" with title "CC Manager" subtitle "title"`.
fn apple_script(title: &str, body: &str) -> String {
    let quoted = |text: &str| {
        let text: String = text
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
    };
    format!(
        "display notification {} with title \"CC Manager\" subtitle {}",
        quoted(body),
        quoted(title)
    )
}

/// What Claude Code keeps in the Keychain on macOS in place of `.credentials.json`.
/// It is only read.
pub fn keychain_credentials() -> Option<String> {
    if !MAC {
        return None;
    }
    output(
        "security",
        &[
            "find-generic-password",
            "-s",
            "Claude Code-credentials",
            "-w",
        ],
    )
    .filter(|text| !text.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arguments_and_the_environment_are_told_apart() {
        let mut raw = 3i32.to_ne_bytes().to_vec();
        raw.extend_from_slice(b"/usr/local/bin/claude\0\0\0\0");
        raw.extend_from_slice(b"claude\0--name\0Night shift\0");
        raw.extend_from_slice(b"TMUX=/private/tmp/tmux-501/cc-manager,412,0\0TMUX_PANE=%3\0\0");
        raw.extend_from_slice(b"ptr_munge=\0main_stack=\0");
        let (args, env) = procargs(&raw).unwrap();
        assert_eq!(args, ["claude", "--name", "Night shift"]);
        assert_eq!(
            env,
            [
                "TMUX=/private/tmp/tmux-501/cc-manager,412,0",
                "TMUX_PANE=%3"
            ]
        );
        // Cut short, as for a process that is going away.
        assert_eq!(procargs(&raw[..3]), None);
        assert_eq!(procargs(&raw[..30]), None);
    }

    /// Against a real process, on the system the tests run on.
    #[test]
    fn a_running_process_is_read() {
        // A shell that waits for a line that never comes.
        let mut child = Command::new("sh")
            .args(["-c", "read line", "sh", "two words"])
            .env("TMUX", "/tmp/tmux-0/test,1,0")
            .env("TMUX_PANE", "%7")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        // The shell has taken the place of the process that was forked for it.
        std::thread::sleep(std::time::Duration::from_millis(300));
        let pid = child.id();
        let args = process_args(pid);
        let env = process_env(pid).unwrap_or_default();
        let (was_alive, same) = (alive(pid), same_process(pid, None));
        let started_by = parent(pid);
        child.kill().unwrap();
        // It has ended, and nobody has asked for its status yet.
        std::thread::sleep(std::time::Duration::from_millis(200));
        let left_over = alive(pid) || same_process(pid, None);
        child.wait().unwrap();
        assert!(!left_over || MAC);
        assert_eq!(
            args[1..],
            ["-c", "read line", "sh", "two words"],
            "{args:?}"
        );
        assert!(args[0].ends_with("sh"), "{args:?}");
        assert!(env.contains(&"TMUX_PANE=%7".to_string()), "{env:?}");
        assert!(env.contains(&"TMUX=/tmp/tmux-0/test,1,0".to_string()));
        assert!(was_alive && same);
        assert_eq!(started_by, Some(std::process::id()));
        assert_eq!(parent(pid), None);
        assert!(!alive(pid));
        assert!(!same_process(pid, None));
        assert!(!alive(0));
    }

    #[test]
    fn a_notification_is_quoted_for_applescript() {
        let script = apple_script("bulwark needs you", "say \"yes\"\nor C:\\no");
        assert_eq!(
            script,
            "display notification \"say \\\"yes\\\" or C:\\\\no\" with title \"CC Manager\" \
             subtitle \"bulwark needs you\""
        );
    }
}
