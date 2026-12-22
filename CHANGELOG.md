# Changelog

## 0.1.3

- Added: sessions that were open when the computer went down can be brought back. The dashboard says so
  after a restart; `b` starts them all again on the conversations they had, `B` forgets them. Also as
  `cc-manager restore`, with `--list` and `--forget`.

## 0.1.2

- Added: the manager session has rights of its own. It may run `cc-manager` without being asked, Claude Code
  tells it at every start how to run the sessions with it (`cc-manager guide`), and its attempts to start a
  session in a terminal or a tmux of its own are refused. Set with `[manager] grant` and `[manager] strict`.
- Changed: `cc-manager new -c` starts a fresh session when the project has no conversation to continue.
- Fixed: in kitty, Shift+Enter and Ctrl+Enter inside a session sent the prompt instead of starting a new
  line. kitty refuses the key reporting tmux asks for, so sessions are now opened through a translator for
  kitty's keyboard protocol (`kitty_keys`).

## 0.1.1

- Added: Ctrl+Enter inside a session starts a new line in the prompt instead of sending it.
- Added: mouse: a click on a session in the bar opens it and a click on `CC Manager` returns to the
  dashboard; in the dashboard the wheel moves, a click selects and a click on the selected session opens it.

## 0.1.0

First release.

- Added: dashboard listing every running Claude Code session with status, model, effort, context size,
  tokens used and a live preview of its screen.
- Added: sessions hosted in a private tmux server; open with Enter, return with Ctrl+Q, sessions survive
  closing the dashboard.
- Added: new-session dialog with project suggestions, start mode (new, continue, pick), model, effort and name.
- Added: close, rename, send a prompt, and take over a session that runs in another terminal.
- Added: manager session that is pinned, opened with `g` and started when it is not running.
- Added: 5-hour and weekly usage limits read through OAuth, in the dashboard and in the bar above a session.
- Added: the private tmux server has its own configuration and loads `~/.config/cc-manager/tmux.conf` for
  your settings instead of your personal `tmux.conf`.
- Added: another tmux server that hosts only Claude Code sessions gets the built-in configuration when a
  session there is opened.
- Added: the dashboard and the bar above a session look like Claude Code: rules, dim hints, `❯` pointer and
  its accent colour; a rule with the keys separates the bar from the session.
- Added: F2 inside a session opens a shell in its directory; F2 again closes it and returns to the session.
- Added: F3 / F4 inside a session open the previous / next session, also across tmux servers;
  Shift+PageUp scrolls back.
- Added: Ctrl+B Q quits CC Manager from inside a session.
  Quitting or closing the terminal never ends a session.
- Added: a session whose program exits with an error stays listed as `failed` with its last output.
- Added: `list`, `new`, `attach`, `close`, `take-over`, `send`, `peek`, `manager` and `usage` commands, and bash, zsh and
  fish completions.
