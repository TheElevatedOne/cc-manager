# CC Manager

![Static Badge](https://img.shields.io/badge/CLAUDE-VIBECODED?style=for-the-badge&logo=claude&label=VIBECODED&labelColor=%23333333&color=%23de7356) [![AUR Version](https://img.shields.io/aur/version/cc-manager-bin?style=for-the-badge&logo=archlinux)](https://aur.archlinux.org/packages/cc-manager-bin) [![AUR Version](https://img.shields.io/aur/version/cc-manager-git?style=for-the-badge&logo=archlinux)](https://aur.archlinux.org/packages/cc-manager-git)

Claude Code Manager (`cc-manager`) is a terminal dashboard for Linux, macOS and Windows (through WSL) that runs
all your Claude Code sessions in one terminal instead of one tab per project. You see every session with its status, model, effort and tokens,
open one, leave it again, start new ones and close the finished ones. It uses the Claude Code you are already
logged in to: no API key, nothing billed per token.

![The dashboard: the usage limits of the account on top, the sessions with their state, permission mode, model, effort and tokens, and a live preview of the selected session](docs/dashboard.png)

The dashboard is drawn the way Claude Code draws itself: no boxes, thin rules, dim hints, a `❯` pointer and
Claude's accent colour. Dialogs open at the bottom of the screen, like Claude Code's own.

## Contents

- **[Features](#features)**
- **[Requirements](#requirements)**
- **[Installation](#installation)**
- **[Usage](#usage)**
  - [Dashboard keys](#dashboard-keys)
  - [States](#states)
  - [Inside a session](#inside-a-session)
  - [Tabs](#tabs)
  - [Shells](#shells)
  - [Notifications](#notifications)
  - [Model and effort](#model-and-effort)
  - [tmux configuration](#tmux-configuration)
  - [The manager session](#the-manager-session)
  - [After a crash, a restart or a power cut](#after-a-crash-a-restart-or-a-power-cut)
  - [Command line](#command-line)
- **[Configuration](#configuration)**
- **[How it works](#how-it-works)**
- **[Limitations](#limitations)**
- **[License](#license)**

## Features

- **One terminal**: every session started here lives in a private tmux server. <kbd>Enter</kbd> opens a
  session full screen, <kbd>Ctrl</kbd>+<kbd>Q</kbd> returns to the dashboard.
- **Sessions survive**: quit the dashboard or close the terminal and the sessions keep running. Start
  `cc-manager` again and they are back.
- **Sees every session**: sessions running in other terminals or other tmux servers are listed too, read from
  Claude Code's own registry. A session in another terminal can be taken over with one key.
- **Every state**: working, idle, done, failed with its exit code, and *needs you* with the reason
  (permission prompt, question, plan approval, trust this folder, login). The permission mode is shown next
  to it, plan mode included.
- **Per session**: model, effort, tokens in the context window, tokens used (input, output, cache writes and
  reads, subagents), the last prompt, time of the last change, and a live preview of its screen.
- **Answer without opening**: a permission prompt or a question is answered from the dashboard, one key goes
  to the next session that needs you, and a prompt can be sent to several sessions at once.
- **Notifications**: a desktop notification when a session needs you, has finished a long turn, failed or
  ended, and a command of your own for a push to a phone.
- **Tabs like in a browser**: move them with keys or by dragging, and name them without touching the name
  Claude Code gave the session. Order and names survive a restart.
- **Shells that stay**: <kbd>F2</kbd> switches between Claude and a shell in the project directory. The shell
  keeps running in the background, and a session can have several.
- **Continues where you stopped**: a session started in a directory that has a conversation continues it.
- **One model and effort**: new sessions get the model and effort set in the manager. `/model` in one session
  does not change what the next one starts with.
- **Usage limits**: the 5-hour session and weekly percentages of the account with their reset times, in the
  dashboard and in the bar above every open session. When the plan has a limit of its own for some models,
  such as the weekly limit of the Fable models, that is shown next to them.
- **Manager session**: one session for telling Claude to open, check and close the others. CC Manager creates
  it with the name, directory and permission mode you choose, with Remote Control on, and can start it at
  login with a systemd user service. It is pinned to the top and <kbd>g</kbd> opens it.
- **Recovery**: a session is remembered until you close it. After a crash, a restart or a power cut the
  sessions are still in the list, and one key starts them again, each on the conversation it had.
- **Scriptable**: `cc-manager list|new|send|peek|rename|move|close` do the same from a shell, so the manager
  session itself can run the others.
- **No API**: usage comes from the OAuth token Claude Code stores, everything else from files on disk.

## Requirements

- Linux, macOS, or Windows with [WSL](https://learn.microsoft.com/windows/wsl/install)
- [Claude Code](https://code.claude.com) 2.1 or newer, logged in
- tmux 3.4 or newer
- Linux: `notify-send` (libnotify) and a notification daemon, for desktop notifications (optional)
- Rust 1.88 or newer, to build

The sessions live in tmux on every system. What differs:

| | Linux | macOS | Windows |
| --- | --- | --- | --- |
| Runs | natively | natively (Apple Silicon and Intel) | in WSL, started from Windows by a launcher |
| Start at login | systemd user service | launchd agent | systemd user service, when WSL has systemd on |
| Notifications | `notify-send` | Notification Centre, through `osascript` | the `[notify] command` only |
| Account token for the usage limits | `~/.claude/.credentials.json` | the Keychain | `~/.claude/.credentials.json` in WSL |

Configuration and state are in `~/.config/cc-manager` and `~/.local/state/cc-manager` on all of them.

## Installation

### Arch Linux (AUR)

| Package | Installs |
| --- | --- |
| [cc-manager-bin](https://aur.archlinux.org/packages/cc-manager-bin) | The binary of the latest release |
| [cc-manager-git](https://aur.archlinux.org/packages/cc-manager-git) | A build of the current `main` branch |

```sh
yay -S cc-manager-bin
```

### Release tarball

The [releases](https://github.com/TheElevatedOne/cc-manager/releases) have an x86_64 Linux tarball laid out
like `/usr`, built on Arch Linux:

```sh
tar xf cc-manager-0.3.0-linux-x86_64.tar.gz
sudo cp -a cc-manager-0.3.0-linux-x86_64/bin cc-manager-0.3.0-linux-x86_64/share /usr/local/
```

### Building

```sh
git clone https://github.com/TheElevatedOne/cc-manager
cd cc-manager
make
sudo make install            # to /usr/local; PREFIX=/usr DESTDIR=... are honoured
```

`make install` puts the binary in `bin`, the bash, zsh and fish completions in their `share` directories and
the example configuration files in `share/doc/cc-manager`. `make test` runs the tests; one of them needs tmux.
`tests/roundtrip.sh` drives the command line through whole sessions with `cat` in place of Claude Code.
`tests/recovery.sh` ends sessions in every way they can end and checks which of them are remembered.

### macOS

```sh
brew install tmux rust
git clone https://github.com/TheElevatedOne/cc-manager
cd cc-manager
make
sudo make install            # to /usr/local
```

The releases also have `cc-manager-<version>-macos-arm64.tar.gz` and `-macos-x86_64.tar.gz`, laid out like
the Linux tarball. A downloaded binary is not signed: take the quarantine mark off before the
first start with `xattr -d com.apple.quarantine bin/cc-manager`.

### Windows (WSL)

Windows has no tmux, so CC Manager runs in WSL, beside Claude Code, and manages the sessions there. Claude
Code and tmux must be installed in WSL (`sudo apt install tmux`).

Inside WSL it is an ordinary Linux program: build it as under [Building](#building), or use the Linux
tarball, and run `cc-manager` in a WSL terminal.

To start it from Windows Terminal, PowerShell or cmd as well, the releases have
`cc-manager-<version>-windows-wsl-x86_64.zip`: the program, built statically so that it runs in every
distribution, a launcher and an install script. Unpack it and run:

```powershell
powershell -ExecutionPolicy Bypass -File install.ps1
```

The script copies the program to `~/.local/bin/cc-manager` in your default distribution (`-Distribution
<name>` picks another) and puts `cc-manager.cmd` in `%LOCALAPPDATA%\Programs\cc-manager`, which it adds to
your `PATH`. Open a new terminal and run `cc-manager`. `install.ps1 -Uninstall` removes both.

The launcher starts the program in a login shell (`bash -lc`). When Claude Code is not found that way, set
`claude_bin` in `~/.config/cc-manager/config.toml` to its full path.

## Usage

```sh
cc-manager
```

Press <kbd>n</kbd>, type a directory or a few letters of a project you have used Claude Code in, and press
<kbd>Enter</kbd>. The session starts and opens. <kbd>Ctrl</kbd>+<kbd>Q</kbd> brings you back.

### Dashboard keys

| Key | Action |
| --- | --- |
| <kbd>Enter</kbd>, <kbd>l</kbd>, <kbd>→</kbd>, <kbd>1</kbd>–<kbd>9</kbd> | Open the session |
| <kbd>↑</kbd> <kbd>k</kbd> / <kbd>↓</kbd> <kbd>j</kbd> | Select the session above / below |
| <kbd>Home</kbd> / <kbd>End</kbd> | Select the first / the last session |
| <kbd>Shift</kbd>+<kbd>↑</kbd> <kbd>K</kbd> / <kbd>Shift</kbd>+<kbd>↓</kbd> <kbd>J</kbd> | Move the tab up / down |
| <kbd>n</kbd> | Start a session: directory, new / continue / pick a conversation, model, effort, name |
| <kbd>x</kbd>, <kbd>Del</kbd> | Close the session, or forget one that does not run. Its conversation stays on disk |
| <kbd>r</kbd> | Name the tab |
| <kbd>s</kbd> | Open the session in its shell |
| <kbd>i</kbd> | Send a prompt to the session without opening it, or to the marked sessions |
| <kbd>Space</kbd> | Mark the session; <kbd>Esc</kbd> takes the marks off |
| <kbd>a</kbd> | Go to the next session that needs you |
| <kbd>y</kbd> / <kbd>d</kbd> | Answer the question of the session / decline it |
| <kbd>/</kbd> | Filter the list by name, directory or state; <kbd>Esc</kbd> shows all again |
| <kbd>M</kbd> | Turn the notifications of the session off and on |
| <kbd>D</kbd> | Set the model and effort new sessions get |
| <kbd>g</kbd> | Open the manager session, starting it if needed; create it when there is none |
| <kbd>G</kbd> | Create the manager session, or change its name, mode, Remote Control and service |
| <kbd>m</kbd> | Make the session the manager, or stop it being one |
| <kbd>t</kbd> | Take over a session from another terminal: it is ended there and resumed here |
| <kbd>b</kbd> / <kbd>B</kbd> | Start all sessions again that do not run / forget them ([more](#after-a-crash-a-restart-or-a-power-cut)) |
| <kbd>p</kbd> | Show or hide the preview |
| <kbd>u</kbd> | Read the usage limits now |
| <kbd>R</kbd>, <kbd>F5</kbd> | Refresh the list |
| <kbd>?</kbd>, <kbd>F1</kbd> | Help |
| <kbd>q</kbd> | Quit. The sessions keep running |

Every key of this table except the digits can be changed under `[keys]` in the configuration file.
`cc-manager keys` prints the keys as they are set, and the names of the actions.

The mouse works in the list too: the wheel moves, a click selects a session and a click on the selected
session opens it.

The status and the name of a session are never cut as long as there is room: on a narrow terminal the
directory goes first, then the host, the time of the last change, the tokens, the effort, the context and
the model.

In the new-session dialog, <kbd>↑</kbd> <kbd>↓</kbd> pick a suggestion, <kbd>→</kbd> goes into the
suggested directory, <kbd>Tab</kbd> moves to the next field and <kbd>←</kbd> <kbd>→</kbd> change a choice.
When the directory has a conversation, **Start** is set to *continue the latest* and says when it was last
used. When a session already runs on that conversation, the dialog offers to open it instead.

### States

| Shown | Meaning |
| --- | --- |
| `· starting` | Claude Code is starting and has not reported yet |
| `✻ working` | Claude is working. A `!command` and `/compact` count as work too |
| `● idle` | It waits for your next prompt |
| `● done` (green) | It finished working since you last opened it |
| `◆ needs you · …` | It waits for an answer. The reason follows: `permission prompt`, `input needed` (a question with choices), `plan approval`, `trust this folder`, `login`, `first-run setup`, `pick a conversation` |
| `✗ failed · exit N` | Its program exited with an error. The last output is in the preview and <kbd>Enter</kbd> offers to start it again |
| `○ not running` | It ended without you, in a crash, a restart or a power cut. <kbd>Enter</kbd> starts it again, <kbd>x</kbd> forgets it |

A state Claude Code reports that is not in this table is shown under its own name. The first line of the
dashboard counts the sessions that work and that need you.

The **Mode** column is the permission mode of the session: `⏸ plan`, `auto`, `accept edits`, `manual` or
`bypass`. In the list, `★` marks the manager, `✓` a marked session, and the name says when a session has
shells open or is muted.

On a session that needs you, <kbd>y</kbd> shows its question with the choices, read from its screen. Choose
one with the arrows and <kbd>Enter</kbd> or press its number; <kbd>Esc</kbd> leaves the question open.
<kbd>d</kbd> declines it, which presses <kbd>Esc</kbd> in the session. There is no command for this on
purpose: the manager session cannot approve something for you.

### Inside a session

![A session that is open: the bar with a tab for every session and the usage limits, a rule with the keys, and Claude Code below](docs/session.png)

Every key is pressed on its own, like <kbd>Ctrl</kbd>+<kbd>Q</kbd>. The rule under the bar lists them.

| Key | Action |
| --- | --- |
| <kbd>Ctrl</kbd>+<kbd>Q</kbd> | Back to the dashboard |
| <kbd>F3</kbd> / <kbd>F4</kbd>, or <kbd>Ctrl</kbd>+<kbd>PageUp</kbd> / <kbd>Ctrl</kbd>+<kbd>PageDown</kbd> | Previous / next session, in the order of the tabs |
| <kbd>F7</kbd> | The next session that needs you |
| <kbd>Shift</kbd>+<kbd>F3</kbd> / <kbd>Shift</kbd>+<kbd>F4</kbd> | Move the tab to the left / right |
| <kbd>F6</kbd> | Name the tab |
| <kbd>F2</kbd> | To the shell of the session and back |
| <kbd>Shift</kbd>+<kbd>F2</kbd> | One more shell |
| <kbd>Ctrl</kbd>+<kbd>F2</kbd> | The next shell |
| <kbd>Ctrl</kbd>+<kbd>Enter</kbd> | New line in the prompt, like <kbd>Shift</kbd>+<kbd>Enter</kbd>, instead of sending it |
| Click on a tab | Open that session |
| Drag a tab onto another | Move it there |
| Right click on a tab | Name it |
| Click on `CC Manager` | Back to the dashboard |

Above an open session is a bar with one tab per session: the mark of its state, `⏸` when it is in plan
mode, and its name. A tab that needs you is yellow. The usage limits are at the right end of the bar and
stay there however many tabs there are: when the tabs do not fit, their names are cut first, and after that
the bar shows the tabs around the current one with the number of hidden tabs at each end (`‹3`, `2›`). A
click on such a number opens the nearest hidden tab.

A rule under the bar separates it from the session. It lists the keys and, when the session has shells, its
windows.

In kitty, <kbd>Shift</kbd>+<kbd>Enter</kbd> and <kbd>Ctrl</kbd>+<kbd>Enter</kbd> would reach tmux as a plain
<kbd>Enter</kbd> and send the prompt: tmux asks the terminal for xterm's modifyOtherKeys, which kitty refuses.
CC Manager therefore opens sessions through a translator for kitty's own keyboard protocol
(`kitty_keys`), so both keys start a new line as they do in Claude Code outside tmux. Nothing has to be
changed in `kitty.conf`.

tmux's own two-step keys also work: press <kbd>Ctrl</kbd>+<kbd>B</kbd>, release it, then press the second key.
<kbd>n</kbd> and <kbd>p</kbd> are next and previous session, <kbd>d</kbd> returns to the dashboard and
<kbd>Q</kbd> (capital) quits CC Manager without ending a session.

Scrolling is done with the mouse wheel. Claude Code scrolls its own screen, so there is no key for it here;
in a shell the wheel scrolls back through its output, and <kbd>Ctrl</kbd>+<kbd>B</kbd> <kbd>[</kbd> does the
same from the keyboard.

Nothing you do to CC Manager ends a session: not <kbd>q</kbd>, not quitting from inside a session, not closing
the terminal. Only <kbd>x</kbd>, `cc-manager close` or `/exit` in the session do. Start `cc-manager` again to
return.

### Tabs

Tabs keep the order you give them, in the dashboard and in the bar: the manager first, then your order. A
new session is added at the end. Move a tab with <kbd>Shift</kbd>+<kbd>↑</kbd> / <kbd>↓</kbd> in the
dashboard, with <kbd>Shift</kbd>+<kbd>F3</kbd> / <kbd>F4</kbd> inside a session, by dragging it in the bar, or
with `cc-manager move`. While you drag, the bar marks the tab you hold with `⇄` and the tab whose place it
takes when you let go with `▶`.

<kbd>r</kbd> names a session; inside a session <kbd>F6</kbd> or a right click on the tab does the same. The
name is the session's real name: CC Manager types `/rename` into the session, so Claude Code has it too, in
Remote Control and in its own list of conversations. When the session is busy or you have typed something
into it, the tab has the name at once and Claude Code is told as soon as the session sits at an empty prompt.
An empty name gives the tab Claude Code's name back.

Names are kept. Every session is started under a name: the one you give, else the name its conversation
had, else the name of its directory. Without one Claude Code calls a session by made-up words such as
`host-smooth-acorn` until it has a topic, and shows it under them in Remote Control; such a session is
shown under the name of its directory here and gets that name the next time it is started.
`real_names = false` turns both off: tabs then only have names in CC Manager.

Order and names are kept in `~/.local/state/cc-manager/state.json` and come back with the sessions after a
restart.

### Shells

<kbd>F2</kbd> inside a session switches to a shell in the directory of the session, and <kbd>F2</kbd> again
switches back to Claude. The shell is not closed by that: what runs in it keeps running, and its output is
there when you return.

<kbd>Shift</kbd>+<kbd>F2</kbd> opens one more shell, <kbd>Ctrl</kbd>+<kbd>F2</kbd> goes to the next one, and
`exit` closes the shell you are in. When a session has shells, the rule under the bar lists its windows, for
example `claude · zsh · cargo`; click one to go there. In the dashboard <kbd>s</kbd> opens a session in its
shell. Closing a session closes its shells.

### Notifications

A watcher in the background follows the sessions and tells you when one of them

- needs you: a permission prompt, a question, a plan to approve,
- has finished a turn that ran for at least 20 seconds (`min_work_secs`),
- has failed: its program exited with an error,
- has ended while it worked or waited.

Notifications are sent with `notify-send`, one per session: a newer one replaces the older. On macOS they go
to the Notification Centre through `osascript`, which shows them under the name Script Editor and does not
replace older ones. The session you
are looking at in the terminal in use does not tell you that it needs you or has finished, and <kbd>M</kbd>
in the dashboard turns the notifications of one session off.

The watcher is started by the dashboard, by the bar of an open session and by the commands that start
sessions, so it also runs when the dashboard is closed. It ends a minute after the last session is gone.

To be told somewhere else, for example on a phone, set a command. It is run with `sh -c` for every
notification and gets `CCM_EVENT` (`needs-you`, `finished`, `failed` or `ended`), `CCM_SESSION`, `CCM_DIR`,
`CCM_DETAIL` and `CCM_TEXT` (the whole line) in its environment:

```toml
[notify]
command = 'echo "$CCM_EVENT|$CCM_SESSION|$CCM_DETAIL" >> ~/claude-sessions.log'
```

Any program that takes a text works there, such as KDE Connect, ntfy or a webhook called with `curl`.
`[notify]` in the [configuration](#configuration) chooses which events notify. To see why a notification
did not come, stop the watcher and run `cc-manager watch --verbose` in a terminal.

### Model and effort

Claude Code remembers the model and effort you switch to inside a session and starts the next session with
them. CC Manager keeps its own instead: press <kbd>D</kbd> in the dashboard, or run

```sh
cc-manager defaults --model opus --effort high
```

Every session started from CC Manager whose start names no model or effort gets these on its command line,
which wins over what Claude Code remembered. `/model` inside one session therefore changes that session
only. `Claude Code's own` in the dashboard, or `none` on the command line, leaves the choice to Claude Code.

What you set this way is kept in `state.json` and wins over `default_model` and `default_effort` of the
configuration file; `cc-manager defaults --reset` goes back to the file. A manager session with its own
start command is left as it is.

### tmux configuration

The private tmux server does not load your `~/.config/tmux/tmux.conf`. It starts with
`~/.local/state/cc-manager/tmux-cc-manager.conf`, which CC Manager writes on every start, and then loads
`~/.config/cc-manager/tmux.conf` if you created it. Put your own options and key bindings there; they win
over the built-in ones. [data/tmux.example.conf](data/tmux.example.conf) has examples.

A session in another tmux server gets the same configuration when you open it, if that server hosts only
Claude Code sessions: its options, hooks and key bindings are reset to the tmux defaults once, then the
built-in configuration is loaded. This lasts until that server restarts. A server that also hosts other
things keeps its configuration and only gets the <kbd>Ctrl</kbd>+<kbd>Q</kbd> key. Set
`restyle_foreign = false` to leave every other server alone.

### The manager session

The manager is the session you keep for general work, such as telling Claude to open, check or close the
others. <kbd>g</kbd> opens it. When there is none yet, <kbd>g</kbd> asks how it shall be and creates it:

| Field | What it sets |
| --- | --- |
| Name | The name of its tab, of the session in Claude Code, and of the session in Remote Control |
| Directory | Where it runs. The directory is made when it is not there; the default is `~/.local/share/cc-manager/manager` |
| Mode | The permission mode it starts in: Claude Code's own, manual, accept edits, plan, auto or bypass |
| Remote Control | Start it with Remote Control, so that you reach it from the Claude apps. On by default |
| Start at login | A systemd user service that starts it with your session and brings it back when it ends |

<kbd>G</kbd> opens the same form later to change it; the manager starts that way from its next start on.
A session that already runs can be made the manager too: select it and press <kbd>m</kbd>. A session is
the manager when it runs in the manager directory.

The same from the command line:

```sh
cc-manager manager setup --name "Night Shift" --dir ~/night-shift --mode bypass --service
cc-manager manager                         # how it is set up, and whether it runs
cc-manager manager start                   # start it when it is not running
cc-manager manager stop                    # close it
cc-manager manager service on              # the service: on, off, status
```

When it is not running it is started in the manager directory on its last conversation, with
`--name`, `--remote-control` and its permission mode, or with `[manager] command` when you set one. It
gets `CC_MANAGER_ROLE=manager` in its environment. In bypass mode Claude Code asks once whether you
accept that mode; until you have, the manager shows as *needs you · accept bypass mode*.

The manager has rights the other sessions do not. They are written into the manager directory when the
manager is created or chosen, and taken out again when it is cleared or moved:

- it may run `cc-manager` without being asked for permission (`.claude/settings.local.json`),
- at every start, and after every compaction, Claude Code tells it how to run the sessions with
  `cc-manager` (the text of `cc-manager guide`),
- it has the skill `cc-sessions` with the same commands (`.claude/skills/cc-sessions/`), unless you have
  a skill of that name yourself, which then is the one it uses,
- a shell command of its own that would start a Claude session in a terminal or in tmux is refused, so
  every session it starts is hosted by CC Manager and shows up in the dashboard.

A manager that is already running gets them the next time it starts. `[manager] grant = false` turns all
of this off, `[manager] strict = false` only the refusing, `[manager] skill = false` only the skill.

#### The service

`cc-manager manager service on` writes `~/.config/systemd/user/cc-manager.service`, enables it and
starts it. The service is `cc-manager manager run`: it starts the manager session in CC Manager's tmux
server and stays for as long as that session is there. When the session ends or its program fails, the
service starts it again after 15 seconds. `systemctl --user stop cc-manager` closes the manager session
and nothing else; the other sessions go on.

- It starts when you log in. To have it start at boot, before anybody logs in, turn lingering on once:
  `loginctl enable-linger`.
- A service starts with next to no environment. The unit file therefore carries the `PATH` (and locale)
  of the shell the service was turned on from, and the sessions the manager starts have that `PATH` too.
  Turn the service on again after a change to it.
- `cc-manager manager service off` stops and removes it.

On macOS the service is a launchd agent, `~/Library/LaunchAgents/io.github.theelevatedone.cc-manager.plist`,
with the same commands and the same behaviour: it starts when you log in, brings the session back after 15
seconds, and taking it away closes the manager session and nothing else. It cannot start before you log in.
Under WSL the service needs systemd (`systemd=true` under `[boot]` in `/etc/wsl.conf`).

### After a crash, a restart or a power cut

CC Manager remembers every session until you end it. Whatever else ends one, it stays in the list as
`not running`, under the ones that run, with the time it last ran:

| What happened | The session |
| --- | --- |
| You closed it (<kbd>x</kbd>, `cc-manager close`), or quit Claude Code in it (`/exit`, <kbd>Ctrl</kbd>+<kbd>C</kbd> twice, <kbd>Ctrl</kbd>+<kbd>D</kbd>) | is forgotten |
| `/clear` or `/resume` in it | the new conversation takes the place of the old one |
| Claude Code, tmux or the terminal crashed or was killed | is remembered |
| You logged out, the computer was restarted, shut down or lost power, once or several times | is remembered |
| It could not be started again, or its directory is missing | stays remembered |

<kbd>Enter</kbd> on such a row starts the session again and opens it, <kbd>x</kbd> forgets it.
<kbd>b</kbd> starts all of them, <kbd>B</kbd> forgets all. A session comes back in its directory, on the
conversation it had, with the model, effort and permission mode it was started with, under its tab name and
in the order the tabs had. One in which nothing was said yet starts a new conversation. Forgetting a session
does not touch its conversation.

`cc-manager restore` does the same from the command line: without a name for all of them, with names only for
those; `--list` shows them, `--forget` forgets them.

- The sessions are noted every second (`refresh_ms`) by the watcher, the dashboard and the bar, in
  `~/.local/state/cc-manager/sessions.json`. The file is saved at every change, and once a minute without one,
  in a way that a power cut leaves the old list or the new one.
- Sessions in other terminals are remembered too, and start in CC Manager. For those, only quitting Claude
  Code in a shell that stays open counts as closing. Closing the whole terminal window looks like a crash.
- When it cannot be told how a session ended, it is remembered. It takes ten seconds until a session that is
  missing is shown as not running.
- The manager session is not in this list: <kbd>g</kbd> or its service starts it.

### Command line

```text
Usage: cc-manager [OPTIONS] [COMMAND]

Commands:
  list         List the running sessions [alias: ls]
  new          Start a session in a directory or a known project
  attach       Open a session in this terminal [alias: a]
  close        Close a session; its conversation stays on disk
  take-over    Move a session from another terminal here: it is ended there and resumed here
  send         Type a prompt into a session
  rename       Name the tab of a session; Claude Code's own name for it stays
  move         Move the tab of a session
  defaults     Show or set the model and effort of new sessions
  keys         List the keys of the dashboard and of a session
  watch        Watch the sessions in the background and send the notifications
  restart      Start the program of a failed session again
  peek         Print the screen of a session
  manager      Show the manager session, or make a session the manager
  usage        Show the usage limits of the account
  restore      Start the sessions again that ended without you: in a crash, a restart, a power cut
  guide        Print how an agent runs the sessions with cc-manager; the manager session is told this
  completions  Print a shell completion script
  help         Print this message or the help of the given subcommand(s)

Options:
      --config <FILE>  Configuration file [env: CC_MANAGER_CONFIG=]
  -h, --help           Print help
  -V, --version        Print version

Without a command the dashboard opens.
```

A session is named by its tab name, its tmux name, its Claude Code name, its directory name, its pid or the
start of its session id.

```sh
cc-manager new bulwark                     # a known project; continues its latest conversation
cc-manager new bulwark --fresh             # the same project, a new conversation
cc-manager new ~/code/site -m opus -e high # a directory, with model and effort
cc-manager list --json                     # everything the dashboard shows
cc-manager send bulwark "run the tests"    # type a prompt and submit it
cc-manager peek bulwark -l 20              # the last 20 lines of its screen
cc-manager rename bulwark Rust rewrite     # name its tab; without a name it gets Claude Code's again
cc-manager move bulwark first              # left, right, first, last, or a place counted from 1
cc-manager restart bulwark                 # start a failed session again
cc-manager close bulwark
cc-manager usage                           # session, week, and the limit of the Fable models if there is one
```

`new` continues the latest conversation of the directory when it has one. When a session already runs in
that directory it starts a new conversation and says so, because two sessions cannot share one.

In `list --json`, `status` is Claude Code's own word (`busy`, `idle`, `waiting`, …) and `state` what the
dashboard shows; `waiting_for`, `mode` and `shells` are there too.

## Configuration

`~/.config/cc-manager/config.toml` is optional and is never created by the program. Every key with its default
is in [data/config.example.toml](data/config.example.toml).

| Key | Default | Meaning |
| --- | --- | --- |
| `claude_bin` | `"claude"` | Program started for a session |
| `default_args` | `[]` | Arguments added to every session started here |
| `project_roots` | `[]` | Globs of project directories for the dialog and `new`, e.g. `"~/workdir/*/*"` |
| `only_dirs` | `[]` | Manage only the sessions in these directories and below them. Empty: all sessions |
| `models` | `["fable", "opus", "sonnet", "haiku"]` | Models offered in the dialog |
| `default_model` / `default_effort` | `""` | Model and effort of a session whose start names none. Empty: Claude Code's own. <kbd>D</kbd> and `cc-manager defaults` win over them |
| `socket_name` | `"cc-manager"` | Name of the private tmux server |
| `detach_key` | `"C-q"` | Key that returns to the dashboard, in tmux notation |
| `shell_key` | `"F2"` | Key to the shell of the session and back |
| `shell_new_key` / `shell_next_key` | `"S-F2"` / `"C-F2"` | Keys that open one more shell / go to the next shell |
| `prev_key` / `next_key` | `"F3 C-PPage"` / `"F4 C-NPage"` | Keys that open the previous / next session from inside a session. Every key setting can hold several keys, separated by spaces |
| `move_left_key` / `move_right_key` | `"S-F3"` / `"S-F4"` | Keys that move the tab of the open session |
| `rename_key` | `"F6"` | Key that names the tab of the open session |
| `attention_key` | `"F7"` | Key that opens the next session that needs you |
| `ctrl_enter_newline` | `true` | <kbd>Ctrl</kbd>+<kbd>Enter</kbd> inside a session starts a new line instead of sending the prompt |
| `kitty_keys` | `true` | In kitty, read its keyboard protocol so that <kbd>Shift</kbd>+<kbd>Enter</kbd> and <kbd>Ctrl</kbd>+<kbd>Enter</kbd> are not a plain <kbd>Enter</kbd>. Other terminals are not affected |
| `bind_foreign_detach` | `true` | Bind that key also in other tmux servers when you open a session there |
| `restyle_foreign` | `true` | Give other tmux servers that host only Claude Code sessions the built-in configuration |
| `tmux_conf` | `"~/.config/cc-manager/tmux.conf"` | Your tmux settings, loaded after the built-in ones |
| `show_keys` | `true` | Show the keys in a message when a session is opened and the bar is off |
| `accent` | `"#d77757"` | Accent colour; the default is Claude Code's |
| `status_bar` | `true` | Bar with tabs and usage, and the rule with the keys, above an open session |
| `mouse` | `true` | tmux mouse support inside sessions |
| `refresh_ms` | `1000` | Refresh interval of the dashboard |
| `oauth_usage` | `true` | Read the usage limits from the account |
| `real_names` | `true` | Start every session under its name and rename it in Claude Code when you name its tab |
| `usage_refresh_secs` | `300` | Ask the account for usage again when its last answer is older than this |
| `watcher` | `true` | Run the watcher in the background: notifications, and the list of open sessions for after a restart |
| `[manager] cwd` | unset | Directory of the manager session |
| `[manager] command` | `[]` | Command that starts the manager session |
| `[manager] env` | `{}` | Extra environment for the manager session |
| `[manager] grant` | `true` | Give the manager the right to run `cc-manager` and tell it how, in `.claude/settings.local.json` of its directory |
| `[manager] strict` | `true` | Refuse the manager's commands that start a session in a terminal or a tmux of its own |
| `[manager] name` | unset | Name of the manager session: of its tab, in Claude Code and in Remote Control |
| `[manager] permission_mode` | unset | `bypass`, `auto`, `accept-edits`, `plan` or `manual`; unset is the mode Claude Code is set to |
| `[manager] remote_control` | `true` | Start the manager session with Remote Control |
| `[manager] skill` | `true` | Put the skill `cc-sessions` into the manager directory |
| `[notify] enabled` | `true` | Send notifications |
| `[notify] desktop` | `true` | Desktop notifications with `notify-send` |
| `[notify] needs_you` | `true` | Notify when a session waits for an answer |
| `[notify] finished` | `true` | Notify when a session has finished a turn |
| `[notify] min_work_secs` | `20` | A turn shorter than this is not worth a notification |
| `[notify] failed` | `true` | Notify when the program of a session exits with an error |
| `[notify] ended` | `true` | Notify when a session is gone while it worked or waited |
| `[notify] quiet_when_viewing` | `true` | Nothing for the session that is on screen in the terminal in use |
| `[notify] command` | `""` | Shell command run for every notification, see [Notifications](#notifications) |
| `[keys]` | `{}` | Dashboard keys by action, such as `close = "x ctrl+w"`. `cc-manager keys` lists the actions |

What you set in the dashboard (the manager, the order and names of the tabs, muted sessions, model and
effort) is kept in `~/.local/state/cc-manager/state.json`, the sessions you have not closed in
`sessions.json` next to it.

## How it works

- **Sessions** come from `~/.claude/sessions/<pid>.json`, which Claude Code writes for every running session.
  The tmux pane of a session is found through the `TMUX` variables of its process.
- **States** are what Claude Code reports there (`status`, `waitingFor`). What it does not report is read
  from the screen of the session in tmux: the permission mode in the last line, the question of a session
  that has not reported yet (trust this folder, login), and the choices of a question.
- **Model, effort and tokens** are read from the transcripts in `~/.claude/projects/`. Only what was appended
  since the last refresh is parsed.
- **Usage limits** come from `https://api.anthropic.com/api/oauth/usage` with the token in
  `~/.claude/.credentials.json`. The token is only read and sent to that one address, once in
  `usage_refresh_secs`. If a status line script caches session and week in `~/.cache/claude-statusline/`, the
  newer of the two is shown for those; the limits of single models are known to the account only.
- **Hosting** is done by tmux on the socket `cc-manager`, separate from your own tmux server and its
  configuration. The server is a daemon of its own, so it outlives the dashboard and the terminal. Claude
  runs in the first window of its tmux session, each shell in a further one.
- **Opening a session** is tmux attaching to it in your terminal. CC Manager keeps the terminal on one
  screen from its start to its end and has every tmux client draw over what is there: for that client only,
  tmux does not switch to the alternate screen and back, does not clear, and prints no `[detached]`. The
  dashboard, a session and the next session replace each other frame by frame, and the bar with the tabs is
  part of the first frame.
- **Notifications** come from `cc-manager watch`, one background process that compares the states of the
  sessions once a second.

## Limitations

- A session in a plain terminal (not tmux) can be listed and closed, but not opened, previewed or answered.
  Take it over with <kbd>t</kbd>.
- Taking a session over ends the running process first; a response in progress is interrupted.
- The usage endpoint is not documented by Anthropic and may change. The dashboard then shows what the status
  line cache knows, or `n/a`.
- The permission mode and the questions are read from the screen of the session. A Claude Code release that
  words them differently shows `needs you` without its reason, or no mode, until CC Manager follows.
- Answering from the dashboard works for questions with a list of choices. For anything typed, open the
  session.
- A pane where something other than Claude Code runs stays `starting`.
- A session whose program exits with an error stays in the list as `failed`, with its last output in the
  preview, until you start it again with <kbd>Enter</kbd> or close it with <kbd>x</kbd>.
- Desktop notifications need `notify-send` and a running notification daemon.
- On Windows only the sessions in WSL are managed, not Claude Code started in PowerShell or cmd.
- The macOS and Windows packages are built and tested on GitHub's runners, with a stand-in for Claude Code.
  They have not been used on a real Mac or Windows desktop yet: please report what does not work.

## License

[GPL-3.0-or-later](LICENSE)
