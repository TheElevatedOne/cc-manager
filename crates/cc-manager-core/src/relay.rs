//! Opening a session from kitty.
//!
//! tmux asks the terminal for xterm's modifyOtherKeys to tell Shift+Enter and Ctrl+Enter from Enter.
//! kitty refuses that and keeps sending a plain Enter; it only tells them apart in its own keyboard
//! protocol. tmux reads part of that protocol only: Escape, F1, F2, F4, the keypad and every key
//! pressed while Num Lock or Caps Lock is on arrive in a form it passes on as garbage.
//!
//! So the tmux client runs in a pseudo terminal here. What it draws goes to the real terminal
//! unchanged, with kitty's protocol switched on for as long as the client runs. What is typed is
//! rewritten into the forms tmux reads.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitStatus, Stdio};

/// kitty's keyboard protocol, "disambiguate escape codes" only.
const PUSH: &[u8] = b"\x1b[>1u";
const POP: &[u8] = b"\x1b[<u";
/// Switching to the alternate screen (`h`) and back (`l`). The manager holds that screen for as long
/// as it runs, and the client is told not to switch; if one does all the same, it stays here.
const ALT_SCREEN: &[u8] = b"\x1b[?1049";
const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";
/// How long a cut off escape sequence is waited for, in milliseconds.
const WAIT_MS: i32 = 30;

/// Whether sessions are opened through the relay: only from kitty, and only on a real terminal.
pub fn wanted(enabled: bool) -> bool {
    enabled
        && std::env::var("TERM").is_ok_and(|term| term.starts_with("xterm-kitty"))
        && unsafe { libc::isatty(0) == 1 && libc::isatty(1) == 1 }
}

/// Rewrites what kitty sends in its keyboard protocol into what tmux reads.
#[derive(Default)]
pub struct Keys {
    /// The start of an escape sequence whose end has not arrived yet.
    pending: Vec<u8>,
    /// Inside a bracketed paste, which is passed on as it is.
    paste: bool,
}

impl Keys {
    pub fn feed(&mut self, input: &[u8], out: &mut Vec<u8>) {
        let mut data = std::mem::take(&mut self.pending);
        data.extend_from_slice(input);
        let mut i = 0;
        while i < data.len() {
            if self.paste {
                let rest = &data[i..];
                if let Some(at) = find(rest, PASTE_END) {
                    out.extend_from_slice(&rest[..at + PASTE_END.len()]);
                    i += at + PASTE_END.len();
                    self.paste = false;
                    continue;
                }
                // The end mark may be cut in two.
                let keep = (1..PASTE_END.len())
                    .rev()
                    .find(|n| rest.ends_with(&PASTE_END[..*n]))
                    .unwrap_or(0);
                out.extend_from_slice(&rest[..rest.len() - keep]);
                self.pending = rest[rest.len() - keep..].to_vec();
                return;
            }
            if data[i] != 0x1b {
                out.push(data[i]);
                i += 1;
                continue;
            }
            if i + 1 == data.len() {
                self.pending = data[i..].to_vec();
                return;
            }
            if data[i + 1] != b'[' {
                out.push(0x1b);
                i += 1;
                continue;
            }
            let mut end = i + 2;
            while end < data.len() && (0x20..=0x3f).contains(&data[end]) {
                end += 1;
            }
            if end == data.len() {
                if data.len() - i > 64 {
                    out.extend_from_slice(&data[i..]);
                } else {
                    self.pending = data[i..].to_vec();
                }
                return;
            }
            if !(0x40..=0x7e).contains(&data[end]) {
                out.push(0x1b);
                i += 1;
                continue;
            }
            let sequence = &data[i..=end];
            if sequence == PASTE_START {
                self.paste = true;
                out.extend_from_slice(sequence);
            } else if !translate(&data[i + 2..end], data[end], out) {
                out.extend_from_slice(sequence);
            }
            i = end + 1;
        }
    }

    /// Whether a cut off sequence is held back.
    pub fn waiting(&self) -> bool {
        !self.paste && !self.pending.is_empty()
    }

    /// Gives up on the rest of a sequence and passes on what is held back.
    pub fn flush(&mut self, out: &mut Vec<u8>) {
        if !self.paste {
            out.append(&mut self.pending);
        }
    }
}

enum Key {
    /// A character, or Escape, Enter, Tab and Backspace by their codes.
    Char(u32),
    /// `CSI 1 ; modifiers letter`: the arrows, Home, End and F1 to F4.
    Letter(u8),
    /// `CSI number ; modifiers ~`: Insert, Delete, the page keys and F5 up.
    Tilde(u32),
}

/// Rewrites one `CSI parameters final` key. False means it is not a key and stays as it is.
fn translate(params: &[u8], fin: u8, out: &mut Vec<u8>) -> bool {
    if !matches!(fin, b'u' | b'~' | b'A'..=b'F' | b'H' | b'P' | b'Q' | b'S') {
        return false;
    }
    // Mouse reports and the terminal's answers carry a marker such as `<` or `?`.
    if params
        .iter()
        .any(|b| !(b.is_ascii_digit() || matches!(b, b';' | b':')))
    {
        return false;
    }
    // Of `number:alternates ; modifiers:event` only the first part of each field matters here.
    let fields: Vec<Option<u32>> = params
        .split(|b| *b == b';')
        .map(|field| {
            let first = field.split(|b| *b == b':').next().unwrap_or_default();
            std::str::from_utf8(first).ok()?.parse().ok()
        })
        .collect();
    // `CSI 27 ; modifiers ; key ~` is xterm's form, which tmux reads.
    if fields.len() > 2 {
        return false;
    }
    let number = fields.first().copied().flatten();
    let modifiers = fields
        .get(1)
        .copied()
        .flatten()
        .unwrap_or(1)
        .saturating_sub(1);
    // Shift, Alt and Ctrl are all tmux knows. Num Lock and Caps Lock (64, 128) are dropped, and a key
    // held with Super, Hyper or Meta (8, 16, 32) is not for the session.
    if modifiers & 0b11_1000 != 0 {
        return true;
    }
    let modifiers = modifiers & 0b111;
    let key = match (fin, number) {
        (b'u', None) => return false,
        (b'u', Some(number)) => match number {
            57399..=57408 => Key::Char(u32::from(b'0') + number - 57399),
            57409 => Key::Char(u32::from(b'.')),
            57410 => Key::Char(u32::from(b'/')),
            57411 => Key::Char(u32::from(b'*')),
            57412 => Key::Char(u32::from(b'-')),
            57413 => Key::Char(u32::from(b'+')),
            57414 => Key::Char(13),
            57415 => Key::Char(u32::from(b'=')),
            57416 => Key::Char(u32::from(b',')),
            57417 => Key::Letter(b'D'),
            57418 => Key::Letter(b'C'),
            57419 => Key::Letter(b'A'),
            57420 => Key::Letter(b'B'),
            57421 => Key::Tilde(5),
            57422 => Key::Tilde(6),
            57423 => Key::Letter(b'H'),
            57424 => Key::Letter(b'F'),
            57425 => Key::Tilde(2),
            57426 => Key::Tilde(3),
            57427 => Key::Letter(b'E'),
            // Caps Lock, Print Screen, the media keys and so on: tmux has no name for them.
            57344..=63743 => return true,
            number => Key::Char(number),
        },
        // kitty sends F3 as `CSI 13 ~`, because `CSI R` is also the answer to a cursor query.
        (b'~', Some(13)) => Key::Letter(b'R'),
        (b'~', Some(number)) => Key::Tilde(number),
        (b'~', None) => return false,
        (letter, _) => Key::Letter(letter),
    };
    let text = match key {
        Key::Char(code) if modifiers == 0 => {
            char::from_u32(code).map(String::from).unwrap_or_default()
        }
        Key::Char(code) => format!("\x1b[{code};{}u", modifiers + 1),
        Key::Letter(letter @ b'P'..=b'S') if modifiers == 0 => format!("\x1bO{}", letter as char),
        Key::Letter(letter) if modifiers == 0 => format!("\x1b[{}", letter as char),
        Key::Letter(letter) => format!("\x1b[1;{}{}", modifiers + 1, letter as char),
        Key::Tilde(number) if modifiers == 0 => format!("\x1b[{number}~"),
        Key::Tilde(number) => format!("\x1b[{number};{}~", modifiers + 1),
    };
    out.extend_from_slice(text.as_bytes());
    true
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Passes on what tmux draws, without a switch to the alternate screen or back.
fn draw(mut data: &[u8], out: &mut Vec<u8>) {
    while let Some(at) = find(data, ALT_SCREEN) {
        let after = at + ALT_SCREEN.len();
        match data.get(after) {
            Some(b'h' | b'l') => {
                out.extend_from_slice(&data[..at]);
                data = &data[after + 1..];
            }
            _ => {
                out.extend_from_slice(&data[..after]);
                data = &data[after..];
            }
        }
    }
    out.extend_from_slice(data);
}

fn check(result: libc::c_int) -> io::Result<libc::c_int> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

fn read(fd: RawFd, buf: &mut [u8]) -> io::Result<usize> {
    loop {
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n >= 0 {
            return Ok(n as usize);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

fn write_all(fd: RawFd, mut data: &[u8]) -> io::Result<()> {
    while !data.is_empty() {
        let n = unsafe { libc::write(fd, data.as_ptr().cast(), data.len()) };
        if n >= 0 {
            data = &data[n as usize..];
            continue;
        }
        let error = io::Error::last_os_error();
        match error.kind() {
            io::ErrorKind::Interrupted => {}
            io::ErrorKind::WouldBlock => {
                let mut fds = [libc::pollfd {
                    fd,
                    events: libc::POLLOUT,
                    revents: 0,
                }];
                unsafe { libc::poll(fds.as_mut_ptr(), 1, -1) };
            }
            _ => return Err(error),
        }
    }
    Ok(())
}

pub(crate) fn window_size(fd: RawFd) -> io::Result<libc::winsize> {
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    check(unsafe { libc::ioctl(fd, libc::TIOCGWINSZ as _, &mut size) })?;
    Ok(size)
}

/// The real terminal in raw mode, put back when dropped.
pub(crate) struct Raw(libc::termios);

impl Raw {
    pub(crate) fn enter() -> io::Result<Self> {
        let mut mode: libc::termios = unsafe { std::mem::zeroed() };
        check(unsafe { libc::tcgetattr(0, &mut mode) })?;
        let saved = mode;
        unsafe { libc::cfmakeraw(&mut mode) };
        check(unsafe { libc::tcsetattr(0, libc::TCSANOW, &mode) })?;
        Ok(Self(saved))
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        unsafe { libc::tcsetattr(0, libc::TCSANOW, &self.0) };
    }
}

/// Runs the tmux client in a pseudo terminal and waits for it, like `Command::status`.
/// The pseudo terminal is the client's input, which is where tmux looks for its terminal;
/// where its output goes is left as the command says.
pub fn status(mut command: Command) -> io::Result<ExitStatus> {
    let size = window_size(0)?;
    let (mut master, mut slave) = (0, 0);
    check(unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            // macOS wants it mutable and does not change it.
            std::ptr::from_ref(&size).cast_mut(),
        )
    })?;
    let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
    check(unsafe { libc::fcntl(master.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) })?;
    command
        .stdin(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave));
    unsafe {
        command.pre_exec(|| {
            check(libc::setsid())?;
            check(libc::ioctl(0, libc::TIOCSCTTY as _, 0))?;
            Ok(())
        });
    }
    let mut child = command.spawn()?;
    // The command holds the other end; only the child may keep it open.
    drop(command);

    let (resized, notify) = UnixStream::pair()?;
    resized.set_nonblocking(true)?;
    let signal = signal_hook::low_level::pipe::register(libc::SIGWINCH, notify)?;
    let raw = Raw::enter();
    // On before the client draws, off when it is gone: kitty keeps the mode with the screen, and
    // the screen stays the same one from the dashboard into the session and back.
    let on = write_all(1, PUSH).is_ok();

    let master_fd = master.as_raw_fd();
    let mut keys = Keys::default();
    let mut buf = vec![0u8; 1 << 16];
    let mut out = Vec::with_capacity(1 << 16);
    loop {
        let mut fds = [
            libc::pollfd {
                fd: 0,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: master_fd,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: resized.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let timeout = if keys.waiting() { WAIT_MS } else { -1 };
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
        if ready < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        out.clear();
        if ready == 0 {
            keys.flush(&mut out);
            if write_all(master_fd, &out).is_err() {
                break;
            }
            continue;
        }
        if fds[2].revents != 0 {
            while read(resized.as_raw_fd(), &mut buf).is_ok_and(|n| n > 0) {}
            if let Ok(size) = window_size(0) {
                unsafe { libc::ioctl(master_fd, libc::TIOCSWINSZ as _, &size) };
            }
        }
        if fds[1].revents != 0 {
            match read(master_fd, &mut buf) {
                Ok(n) if n > 0 => {
                    draw(&buf[..n], &mut out);
                    if write_all(1, &out).is_err() {
                        break;
                    }
                    out.clear();
                }
                // The client is gone.
                _ => break,
            }
        }
        if fds[0].revents != 0 {
            match read(0, &mut buf) {
                Ok(n) if n > 0 => {
                    keys.feed(&buf[..n], &mut out);
                    if write_all(master_fd, &out).is_err() {
                        break;
                    }
                }
                // The terminal is gone.
                _ => break,
            }
        }
    }
    signal_hook::low_level::unregister(signal);
    // Closing this end hangs up a client that is still there.
    drop(master);
    let status = child.wait();
    if on {
        let _ = write_all(1, POP);
    }
    drop(raw);
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(input: &[u8]) -> String {
        let mut out = Vec::new();
        Keys::default().feed(input, &mut out);
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn modified_enter_stays_apart_from_enter() {
        assert_eq!(keys(b"\x1b[13;2u"), "\x1b[13;2u");
        assert_eq!(keys(b"\x1b[13;5u"), "\x1b[13;5u");
        assert_eq!(keys(b"\r"), "\r");
    }

    #[test]
    fn lock_keys_do_not_change_a_key() {
        // Shift+Enter, Escape, Up, F2 and Shift+PageUp with Num Lock on.
        assert_eq!(keys(b"\x1b[13;130u"), "\x1b[13;2u");
        assert_eq!(keys(b"\x1b[27;129u"), "\x1b");
        assert_eq!(keys(b"\x1b[1;129A"), "\x1b[A");
        assert_eq!(keys(b"\x1b[1;129Q"), "\x1bOQ");
        assert_eq!(keys(b"\x1b[5;130~"), "\x1b[5;2~");
        // Ctrl+C with Caps Lock and Num Lock on.
        assert_eq!(keys(b"\x1b[99;197u"), "\x1b[99;5u");
    }

    #[test]
    fn keys_tmux_does_not_read_get_their_old_form() {
        assert_eq!(keys(b"\x1b[27u"), "\x1b");
        assert_eq!(
            keys(b"\x1b[P\x1b[Q\x1b[13~\x1b[S"),
            "\x1bOP\x1bOQ\x1bOR\x1bOS"
        );
        assert_eq!(keys(b"\x1b[1;2Q\x1b[13;5~"), "\x1b[1;2Q\x1b[1;5R");
        assert_eq!(keys(b"\x1b[57414u\x1b[57400u\x1b[57417;5u"), "\r1\x1b[1;5D");
        // Caps Lock itself, and a key held with Super.
        assert_eq!(keys(b"a\x1b[57358ub\x1b[120;9uc"), "abc");
    }

    #[test]
    fn everything_else_passes() {
        for input in [
            "plain text ž",
            "\x1b[<0;10;5M\x1b[<0;10;5m",
            "\x1b[?62;4c\x1b[I\x1b[O\x1b[12;40R",
            "\x1b[27;5;13~\x1b[Z\x1bb\x1b[15~\x1b[3~",
            "\x1bP>|kitty(0.51.1)\x1b\\",
        ] {
            assert_eq!(keys(input.as_bytes()), input);
        }
    }

    #[test]
    fn a_paste_is_not_touched() {
        let paste = "\x1b[200~text \x1b[27u \x1b[1;129A\x1b[201~";
        assert_eq!(keys(paste.as_bytes()), paste);
        assert_eq!(
            keys(format!("{paste}\x1b[27u").as_bytes()),
            format!("{paste}\x1b")
        );
    }

    #[test]
    fn sequences_cut_in_two_are_joined() {
        let mut keys = Keys::default();
        let mut out = Vec::new();
        for part in [
            &b"\x1b"[..],
            b"[13;1",
            b"30u\x1b[200~a\x1b[20",
            b"1~\x1b[2",
            b"7u",
        ] {
            keys.feed(part, &mut out);
        }
        assert_eq!(out, b"\x1b[13;2u\x1b[200~a\x1b[201~\x1b");
        // A lone Escape that nothing follows is passed on after the wait.
        keys.feed(b"\x1b", &mut out);
        assert!(keys.waiting());
        out.clear();
        keys.flush(&mut out);
        assert_eq!(out, b"\x1b");
    }

    #[test]
    fn a_client_does_not_switch_the_screen() {
        let mut out = Vec::new();
        draw(b"a\x1b[?1049hb", &mut out);
        assert_eq!(out, b"ab");
        out.clear();
        draw(b"c\x1b[?1049ld\x1b[?1049l", &mut out);
        assert_eq!(out, b"cd");
        // Everything else is passed on as it is, other modes too.
        out.clear();
        draw(b"\x1b[?2026h\x1b[?1049$p\x1b[?25l\x1b[?2026l", &mut out);
        assert_eq!(out, b"\x1b[?2026h\x1b[?1049$p\x1b[?25l\x1b[?2026l");
    }
}
