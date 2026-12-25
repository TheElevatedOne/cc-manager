# Changelog

## 0.3.1

- Changed: a session is remembered until you end it: by closing it, or by quitting Claude Code in it. Until now
  the list held what ran at the last look, so a restart that closed the sessions one after another left an
  empty one, and a crash of tmux or the terminal was not noticed at all. Now a session stays in the list after
  a crash, a kill, a logout, a restart and a power cut, however many follow each other.
- Added: sessions that do not run are rows in the dashboard, `not running`, with the time they last ran.
  `enter` starts one again and opens it, `x` forgets it; `b` starts all, `B` forgets all.
- Added: `cc-manager restore` takes names, to start or forget (`--forget`) only those. `cc-manager list` says
  when there are sessions to start again.
- Fixed: a session that could not be started again, or that failed right after it was, is no longer forgotten.
- Fixed: a session whose program failed gets its own conversation back when it is started again, not a new one.
- Fixed: a power cut could leave the saved lists empty on file systems such as XFS.

## 0.3.0

- Added: macOS, on Apple Silicon and Intel. The releases have a tarball for each. Notifications go to the
  Notification Centre, the account token is read from the Keychain, and the manager service is a launchd
  agent. Built and tested on GitHub's runners only, not on a real Mac yet.
- Added: Windows, through WSL. The release has `cc-manager-<version>-windows-wsl-x86_64.zip`: the Linux
  program built statically, `cc-manager.cmd`, which starts it from Windows Terminal, PowerShell or cmd, and
  `install.ps1`, which puts both in place. It manages the sessions in WSL.
- Added: the limit a plan has for single models, such as Fable, is shown beside session and week: in the
  dashboard, in the bar of an open session and in `cc-manager usage`.
- Added: the manager session is created in the dashboard (`G`, or `g` when there is none) or with
  `cc-manager manager setup`: its name, its directory, its permission mode and Remote Control, which is on
  unless you turn it off. It gets the right to run `cc-manager` and a skill that says how.
- Added: the manager session as a service that starts at login and brings the session back when it ends
  (`cc-manager manager service on`, or "Start at login" in the form): a systemd user service, on macOS a
  launchd agent. Stopping it closes the manager session and nothing else.
- Added: while a tab is dragged in the bar, the tab you hold and the place it lands are marked.
- Changed: the names are the sessions' real names. Naming a tab renames the session in Claude Code
  (`/rename`), so Remote Control shows it too, and every session is started under a name: the one given,
  else the one its conversation had, else its directory's. `real_names = false` turns this off.
- Changed: the usage endpoint is asked on its own clock, so the numbers no longer go stale while a status
  line keeps its cache fresh.
- Fixed: opening a session and switching between sessions flashed the terminal's own screen, a line
  `[detached]` and an empty bar for a frame. The session is now drawn over the dashboard in one step, with
  its tabs.
- Fixed: `cc-manager attach` printed `[detached]` when the session was left.
- Fixed: the bar of an open session waited for the usage request before it showed the tabs.

## 0.2.0

- Added: every state of a session is shown: working, idle, done, failed with its exit code, and *needs you*
  with the reason (permission prompt, question, plan approval, trust this folder, login, the conversation
  picker). The first line of the dashboard counts the sessions that work and that need you.
- Added: the permission mode of every session (plan, auto, accept edits, manual, bypass). Plan mode is
  marked on the tab in the bar too.
- Added: notifications. A watcher in the background sends a desktop notification when a session needs you,
  has finished a turn of 20 seconds or more, failed or ended. `[notify]` chooses the events and can run a
  command of your own, for a push to a phone; `M` mutes one session.
- Added: a permission prompt or a question is answered from the dashboard with `y` and declined with `d`.
  `a`, and `F7` inside a session, go to the next session that needs you.
- Added: tabs can be moved (`Shift+↑` / `Shift+↓`, inside a session `Shift+F3` / `Shift+F4` or by dragging
  the tab, `cc-manager move`) and named (`r`, inside a session `F6` or a right click, `cc-manager rename`).
  Order and names survive a restart.
- Added: more than one shell per session. `Shift+F2` opens one more, `Ctrl+F2` goes to the next, `s` in the
  dashboard opens a session in its shell, and the rule under the bar lists the windows of the session.
- Added: one model and effort for new sessions, set with `D` or `cc-manager defaults`. `/model` inside one
  session no longer changes what the next session starts with.
- Added: one prompt to several sessions (`Space` marks them, `i` sends) and a filter for the list (`/`).
- Added: every dashboard key can be changed under `[keys]`; `cc-manager keys` lists them. `Ctrl+PageUp` and
  `Ctrl+PageDown` also go to the previous and next session.
- Added: a failed session is started again with `Enter` or `cc-manager restart`.
- Added: `only_dirs` limits the manager to the sessions in some directories.
- Changed: a session started in a directory that has a conversation continues it, in the dashboard and with
  `cc-manager new`. `--fresh` starts a new conversation.
- Changed: `F2` no longer closes the shell of a session. It switches between Claude and the shell, which
  keeps running; `exit` closes it.
- Changed: `r` names the tab instead of typing `/rename` into the session. Claude Code's name is kept.
- Changed: when the tabs do not fit the bar, their names are cut and then only the tabs around the current
  one are shown, so the usage limits stay in view.
- Changed: the dashboard no longer cuts the names of the sessions while there is room. A narrow terminal
  leaves out the directory first, then other columns.
- Changed: a session Claude Code has only made-up words for is shown under the name of its directory.
- Changed: `list --json` has `state`, `waiting_for`, `mode` and `shells`; `status` stays Claude Code's word.
- Removed: `Shift+PageUp` inside a session. Claude Code scrolls its own screen with the mouse wheel, so the
  key did nothing there.
- Fixed: a session waiting at the trust question or at the conversation picker was shown as `starting` or
  `running`.
- Fixed: after a restart, a session in which nothing had been said yet was not brought back. It starts a new
  conversation now.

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
