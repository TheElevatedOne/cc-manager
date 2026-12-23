#!/bin/sh
# Drives the command line through whole sessions: start, list, send, peek, rename, move, the
# manager session, defaults, a program that fails, close. No Claude Code is needed: `cat`
# stands in for it, so only the session handling is checked.
#
#   tests/roundtrip.sh [path/to/cc-manager] [tmux socket name]
#
# It uses a tmux server, a state directory and a configuration of its own; conversations
# are looked for under CLAUDE_CONFIG_DIR, which is a new directory too unless it is set.
set -eu

bin=${1:-target/release/cc-manager}
socket=${2:-ccm-roundtrip}
case $bin in /*) ;; *) bin=$PWD/$bin ;; esac
# The real path: on macOS the temporary directory is reached through a link.
dir=$(cd "$(mktemp -d)" && pwd -P)
trap 'tmux -L "$socket" kill-server 2>/dev/null || true; rm -rf "$dir"' EXIT
export XDG_STATE_HOME="$dir/state"
export XDG_CACHE_HOME="$dir/cache"
export CLAUDE_CONFIG_DIR="${CLAUDE_CONFIG_DIR:-$dir/claude}"
unset TMUX TMUX_PANE

config() {
  printf 'claude_bin = "sh"\ndefault_args = ["-c", "%s"]\nsocket_name = "%s"\noauth_usage = false\nwatcher = false\n' "$1" "$socket" > "$dir/config.toml"
}
ccm() { "$bin" --config "$dir/config.toml" "$@"; }

config cat
ccm list
ccm usage
ccm new "$dir" --name roundtrip
ccm list | grep -q "roundtrip.*managed:roundtrip"
ccm list --json | grep -q '"tmux": "roundtrip"'
ccm send roundtrip "hello from ci"
sleep 1
ccm peek roundtrip | grep -q "hello from ci"
ccm status-line --current roundtrip | grep -q roundtrip
ccm manager roundtrip | grep -q roundtrip
ccm manager --clear
# A manager session of its own: its directory, its rights and skill, its start.
ccm manager setup --name "CI Manager" --dir "$dir/manager" --mode plan --no-start | grep -q "mode.plan"
grep -q cc-manager "$dir/manager/.claude/settings.local.json"
grep -q "cc-manager new" "$dir/manager/.claude/skills/cc-sessions/SKILL.md"
ccm manager start
ccm list | grep -q "CI-Manager\*"
ccm manager stop
! ccm list | grep -q CI-Manager
ccm manager --clear
test ! -e "$dir/manager/.claude/skills"
# Tabs: a name of their own and an order.
ccm new "$dir" --name second
ccm rename roundtrip First tab
ccm list | grep -q "First tab.*managed:roundtrip"
ccm move second first
ccm list | sed -n 2p | grep -q second
ccm rename roundtrip
ccm close second
# The model and effort of the manager go to every session; a session
# in a directory that has a conversation continues it.
ccm defaults --model sonnet --effort low | grep -q "sonnet.*set in the manager"
mkdir -p "$dir/project"
real=$(cd "$dir/project" && pwd -P)
saved="$CLAUDE_CONFIG_DIR/projects/$(printf %s "$real" | sed 's/[^a-zA-Z0-9]/-/g')"
mkdir -p "$saved" && echo '{}' > "$saved/00000000-0000-0000-0000-000000000000.jsonl"
ccm new "$dir/project" --name goes-on
tmux -L "$socket" list-panes -a -F '#{session_name} #{pane_start_command}' > "$dir/started"
grep -q "goes-on.*--continue.*--model sonnet.*--effort low" "$dir/started"
ccm new "$dir/project" --name fresh --fresh --model opus
tmux -L "$socket" list-panes -a -F '#{session_name} #{pane_start_command}' > "$dir/started"
grep "^fresh " "$dir/started" | grep -q -- "--model opus"
! grep "^fresh " "$dir/started" | grep -q -- "--continue"
ccm close goes-on
ccm close fresh
ccm defaults --reset
ccm keys | grep -q "back to the dashboard"
ccm close roundtrip
! ccm list | grep -q roundtrip
# A program that fails keeps its screen, marked as failed.
config 'sleep 1; echo broken; exit 3'
ccm new "$dir" --name broken
sleep 2
ccm list | grep -q "broken.*failed"
ccm peek broken | grep -q broken
# Its program is gone, its directory is still known.
ccm list --json | grep -q "\"cwd\": \"$dir\""
# It can be started again, and fails again.
ccm restart broken
ccm list | grep -q "broken.*starting"
sleep 2
ccm list | grep -q "broken.*failed · exit 3"
ccm close broken
echo "round trip: ok"
