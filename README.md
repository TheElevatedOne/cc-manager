# CC Manager

![Static Badge](https://img.shields.io/badge/CLAUDE-VIBECODED?style=for-the-badge&logo=claude&label=VIBECODED&labelColor=%23333333&color=%23de7356) [![AUR Version](https://img.shields.io/aur/version/cc-manager-bin?style=for-the-badge&logo=archlinux)](https://aur.archlinux.org/packages/cc-manager-bin) [![AUR Version](https://img.shields.io/aur/version/cc-manager-git?style=for-the-badge&logo=archlinux)](https://aur.archlinux.org/packages/cc-manager-git)

Claude Code Manager (`cc-manager`) is a terminal dashboard for Linux that runs all your Claude Code sessions in
one terminal instead of one tab per project. You see every session with its status, model, effort and tokens,
open one, leave it again, start new ones and close the finished ones. It uses the Claude Code you are already
logged in to: no API key, nothing billed per token.

![The dashboard: usage limits on top, the list of sessions with status, model, effort and tokens, and a live preview of the selected session](docs/screenshot.png)

The dashboard is drawn the way Claude Code draws itself: no boxes, thin rules, dim hints, a `❯` pointer and
Claude's accent colour. Dialogs open at the bottom of the screen, like Claude Code's own.

## Contents

- **[Features](#features)**
- **[Requirements](#requirements)**
- **[Installation](#installation)**
- **[Usage](#usage)**
  - [Dashboard keys](#dashboard-keys)
  - [Inside a session](#inside-a-session)
  - [tmux configuration](#tmux-configuration)
  - [The manager session](#the-manager-session)
  - [After a power cut or a restart](#after-a-power-cut-or-a-restart)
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
- **Per session**: status (`busy`, `idle`, …), model, effort, tokens in the context window, tokens used
  (input, output, cache writes and reads, subagents), time of the last change, and a live preview of its screen.
- **Usage limits**: the 5-hour session and weekly percentages of the account with their reset times, in the
  dashboard and in the bar above every open session.
- **Manager session**: mark one session as the manager. It is pinned to the top, <kbd>g</kbd> opens it and
  starts it when it is not running.
- **Recovery**: after a power cut or a restart, one key starts the sessions again that were open, each on
  the conversation it had.
- **Scriptable**: `cc-manager list|new|send|peek|close` do the same from a shell, so the manager session
  itself can run the others.
- **No API**: usage comes from the OAuth token Claude Code stores, everything else from files on disk.

## Requirements

- Linux (process information is read from `/proc`)
- [Claude Code](https://code.claude.com) 2.1 or newer, logged in
- tmux 3.4 or newer
- Rust 1.88 or newer, to build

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

The [releases](https://github.com/TheElevatedOne/cc-manager/releases) have an x86_64 tarball laid out like
`/usr`, built on Arch Linux:

```sh
tar xf cc-manager-0.1.3-linux-x86_64.tar.gz
sudo cp -a cc-manager-0.1.3-linux-x86_64/bin cc-manager-0.1.3-linux-x86_64/share /usr/local/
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

## Usage

```sh
cc-manager
```

Press <kbd>n</kbd>, type a directory or a few letters of a project you have used Claude Code in, and press
<kbd>Enter</kbd>. The session starts and opens. <kbd>Ctrl</kbd>+<kbd>Q</kbd> brings you back.

### Dashboard keys

| Key | Action |
| --- | --- |
| <kbd>Enter</kbd>, <kbd>l</kbd>, <kbd>1</kbd>–<kbd>9</kbd> | Open the session |
| <kbd>j</kbd> <kbd>k</kbd>, arrows | Move |
| <kbd>n</kbd> | Start a session: directory, new / continue / pick a conversation, model, effort, name |
| <kbd>x</kbd> | Close the session. Its conversation stays on disk |
| <kbd>i</kbd> | Send a prompt to the session without opening it |
| <kbd>r</kbd> | Rename the session (sends `/rename`) |
| <kbd>g</kbd> | Open the manager session, starting it if needed |
| <kbd>m</kbd> | Make the session the manager, or stop it being one |
| <kbd>t</kbd> | Take over a session from another terminal: it is ended there and resumed here |
| <kbd>p</kbd> | Show or hide the preview |
| <kbd>b</kbd> | Bring back the sessions that were open before a restart; <kbd>B</kbd> forgets them |
| <kbd>u</kbd> | Read the usage limits now |
| <kbd>R</kbd> | Refresh the list |
| <kbd>?</kbd> | Help |
| <kbd>q</kbd> | Quit. The sessions keep running |

The mouse works in the list too: the wheel moves, a click selects a session and a click on the selected
session opens it.

In the list, `★` marks the manager and a green `● done` a session that finished working since you last
opened it.

In the new-session dialog, <kbd>↑</kbd> <kbd>↓</kbd> pick a suggestion, <kbd>→</kbd> goes into the
suggested directory, <kbd>Tab</kbd> moves to the next field and <kbd>←</kbd> <kbd>→</kbd> change a choice.

### Inside a session

Every key is pressed on its own, like <kbd>Ctrl</kbd>+<kbd>Q</kbd>. The rule under the bar lists them.

| Key | Action |
| --- | --- |
| <kbd>Ctrl</kbd>+<kbd>Q</kbd> | Back to the dashboard |
| <kbd>F2</kbd> | Open a shell in the directory of the session. <kbd>F2</kbd> again, or `exit`, closes it and returns to the session |
| <kbd>F3</kbd> / <kbd>F4</kbd> | Previous / next session, in the order of the dashboard |
| <kbd>Shift</kbd>+<kbd>PageUp</kbd> | Scroll back; <kbd>q</kbd> leaves scrolling. The mouse wheel works too |
| <kbd>Ctrl</kbd>+<kbd>Enter</kbd> | New line in the prompt, like <kbd>Shift</kbd>+<kbd>Enter</kbd>, instead of sending it |
| Click on a session in the bar | Open that session |
| Click on `CC Manager` in the bar | Back to the dashboard |

Above an open session is a bar with one tab per session and its status, and the usage limits. A rule under
it separates it from the session and lists these keys.

In kitty, <kbd>Shift</kbd>+<kbd>Enter</kbd> and <kbd>Ctrl</kbd>+<kbd>Enter</kbd> would reach tmux as a plain
<kbd>Enter</kbd> and send the prompt: tmux asks the terminal for xterm's modifyOtherKeys, which kitty refuses.
CC Manager therefore opens sessions through a translator for kitty's own keyboard protocol
(`kitty_keys`), so both keys start a new line as they do in Claude Code outside tmux. Nothing has to be
changed in `kitty.conf`.

tmux's own two-step keys also work: press <kbd>Ctrl</kbd>+<kbd>B</kbd>, release it, then press the second key.
<kbd>n</kbd> and <kbd>p</kbd> are next and previous session, <kbd>[</kbd> scrolls back, <kbd>d</kbd> returns to
the dashboard and <kbd>Q</kbd> (capital) quits CC Manager without ending a session.

Nothing you do to CC Manager ends a session: not <kbd>q</kbd>, not quitting from inside a session, not closing
the terminal. Only <kbd>x</kbd>, `cc-manager close` or `/exit` in the session do. Start `cc-manager` again to
return.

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
others. Select it and press <kbd>m</kbd>, or set it in the configuration file. A session is the manager when it
runs in the manager directory.

<kbd>g</kbd> opens it. When it is not running it is started with `[manager] command`, or with
`claude --continue` in the manager directory. It gets `CC_MANAGER_ROLE=manager` in its environment.

The manager has rights the other sessions do not. They are written to `.claude/settings.local.json` in the
manager directory when the manager is chosen, and taken out again when it is cleared or moved:

- it may run `cc-manager` without being asked for permission,
- at every start, and after every compaction, Claude Code tells it how to run the sessions with
  `cc-manager` (the text of `cc-manager guide`),
- a shell command of its own that would start a Claude session in a terminal or in tmux is refused, so
  every session it starts is hosted by CC Manager and shows up in the dashboard.

A manager that is already running gets them the next time it starts. `[manager] grant = false` turns all
of this off, `[manager] strict = false` only the refusing.

### After a power cut or a restart

CC Manager keeps a list of the sessions that run, in `~/.local/state/cc-manager/sessions.json`. When the
computer went down while sessions were open, the dashboard says so on its last line the next time it is
started. <kbd>b</kbd> starts all of them again, each in its directory and on the conversation it had, with
the model, effort and permission mode it was started with. Sessions that already run again are left out.
<kbd>B</kbd> forgets them; their conversations stay on disk.

`cc-manager restore` does the same from the command line, and `cc-manager restore --list` only shows them.
A session you closed yourself is not brought back, and neither is the manager, which has its own way of
starting. The list is brought up to date whenever the dashboard is open, a session opened from it is on
screen, or a `cc-manager` command runs.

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
  peek         Print the screen of a session
  manager      Show the manager session, or make a session the manager
  usage        Show the usage limits of the account
  restore      Start the sessions again that were open when the computer went down
  guide        Print how an agent runs the sessions with cc-manager; the manager session is told this
  completions  Print a shell completion script
  help         Print this message or the help of the given subcommand(s)

Options:
      --config <FILE>  Configuration file [env: CC_MANAGER_CONFIG=]
  -h, --help           Print help
  -V, --version        Print version

Without a command the dashboard opens.
```

A session is named by its tmux name, its Claude Code name, its directory name, its pid or the start of its
session id.

```sh
cc-manager new bulwark --continue          # a known project, latest conversation
cc-manager new ~/code/site -m opus -e high # a directory, with model and effort
cc-manager list --json                     # everything the dashboard shows
cc-manager send bulwark "run the tests"    # type a prompt and submit it
cc-manager peek bulwark -l 20              # the last 20 lines of its screen
cc-manager close bulwark
cc-manager usage
```

## Configuration

`~/.config/cc-manager/config.toml` is optional and is never created by the program. Every key with its default
is in [data/config.example.toml](data/config.example.toml).

| Key | Default | Meaning |
| --- | --- | --- |
| `claude_bin` | `"claude"` | Program started for a session |
| `default_args` | `[]` | Arguments added to every session started here |
| `project_roots` | `[]` | Globs of project directories for the dialog and `new`, e.g. `"~/workdir/*/*"` |
| `models` | `["fable", "opus", "sonnet", "haiku"]` | Models offered in the dialog |
| `socket_name` | `"cc-manager"` | Name of the private tmux server |
| `detach_key` | `"C-q"` | Key that returns to the dashboard, in tmux notation |
| `shell_key` | `"F2"` | Key that opens a shell in the directory of the session and closes it again |
| `prev_key` / `next_key` | `"F3"` / `"F4"` | Keys that open the previous / next session from inside a session |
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
| `usage_refresh_secs` | `300` | Ask for usage only when nothing newer than this is known |
| `[manager] cwd` | unset | Directory of the manager session |
| `[manager] command` | `[]` | Command that starts the manager session |
| `[manager] env` | `{}` | Extra environment for the manager session |
| `[manager] grant` | `true` | Give the manager the right to run `cc-manager` and tell it how, in `.claude/settings.local.json` of its directory |
| `[manager] strict` | `true` | Refuse the manager's commands that start a session in a terminal or a tmux of its own |

The manager chosen with <kbd>m</kbd> is kept in `~/.local/state/cc-manager/state.json`, the sessions that
run in `sessions.json` next to it.

## How it works

- **Sessions** come from `~/.claude/sessions/<pid>.json`, which Claude Code writes for every running session.
  The tmux pane of a session is found through the `TMUX` variables of its process.
- **Model, effort and tokens** are read from the transcripts in `~/.claude/projects/`. Only what was appended
  since the last refresh is parsed.
- **Usage limits** come from `https://api.anthropic.com/api/oauth/usage` with the token in
  `~/.claude/.credentials.json`. The token is only read and sent to that one address. If a status line script
  caches the limits in `~/.cache/claude-statusline/`, the newer of the two is shown.
- **Hosting** is done by tmux on the socket `cc-manager`, separate from your own tmux server and its
  configuration. The server is a daemon of its own, so it outlives the dashboard and the terminal.

## Limitations

- A session in a plain terminal (not tmux) can be listed and closed, but not opened or previewed. Take it
  over with <kbd>t</kbd>.
- Taking a session over ends the running process first; a response in progress is interrupted.
- The usage endpoint is not documented by Anthropic and may change. The dashboard then shows what the status
  line cache knows, or `n/a`.
- Status is what Claude Code reports. A pane where something other than Claude Code runs stays `starting`.
- A session whose program exits with an error stays in the list as `failed`, with its last output in the
  preview, until you close it with <kbd>x</kbd>.

## License

[GPL-3.0-or-later](LICENSE)
