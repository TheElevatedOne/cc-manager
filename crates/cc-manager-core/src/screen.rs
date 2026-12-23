//! The terminal while sessions are open without the dashboard.
//!
//! The tmux clients the manager starts draw on the screen the terminal is on and leave their last
//! frame there, so that going from one session to the next shows nothing in between. Somebody has
//! to hold the alternate screen for them. The dashboard does; a command that opens a session
//! without it, such as `cc-manager attach`, does it with this.

use crate::relay::Raw;
use std::io::Write;

/// The alternate screen, left again when dropped.
pub struct Screen {
    /// Raw mode: nothing typed between two sessions is echoed onto the frame that stays.
    _raw: Option<Raw>,
}

impl Screen {
    /// `None` when this is not a terminal.
    pub fn enter() -> Option<Screen> {
        if unsafe { libc::isatty(0) != 1 || libc::isatty(1) != 1 } {
            return None;
        }
        let raw = Raw::enter().ok();
        let mut out = std::io::stdout();
        let _ = out.write_all(b"\x1b[?1049h\x1b[H\x1b[2J");
        let _ = out.flush();
        Some(Screen { _raw: raw })
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let mut out = std::io::stdout();
        // Colours and the cursor as a client may have left them, then the screen that was there.
        let _ = out.write_all(b"\x1b[0m\x1b[?25h\x1b[?1049l");
        let _ = out.flush();
    }
}
