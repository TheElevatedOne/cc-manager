#!/bin/sh
# The manager session as a service of the system (a systemd user service, on macOS a
# launchd agent): installed, started by the system, brought back when it ends, taken
# away. `cat` stands in for Claude Code. The service is one of its own, named after
# the tmux socket, so a service you have is not touched.
#
#   tests/service.sh [path/to/cc-manager] [tmux socket name]
set -eu

bin=${1:-target/release/cc-manager}
socket=${2:-ccm-service-test}
case $bin in /*) ;; *) bin=$PWD/$bin ;; esac
dir=$(cd "$(mktemp -d)" && pwd -P)
export XDG_STATE_HOME="$dir/state"
export XDG_CACHE_HOME="$dir/cache"
export CLAUDE_CONFIG_DIR="$dir/claude"
unset TMUX TMUX_PANE
printf 'claude_bin = "sh"\ndefault_args = ["-c", "cat"]\nsocket_name = "%s"\noauth_usage = false\nwatcher = false\n' "$socket" > "$dir/config.toml"
ccm() { "$bin" --config "$dir/config.toml" "$@"; }
trap 'ccm manager service off >/dev/null 2>&1 || true; tmux -L "$socket" kill-server 2>/dev/null || true; rm -rf "$dir"' EXIT

# Wait until the list of sessions has, or has not, the manager session.
manager() {
  tries=0
  until ccm list | grep -q "Service-Test"; do
    tries=$((tries + 1))
    if [ "$tries" -gt "$1" ]; then return 1; fi
    sleep 1
  done
}

ccm new "$dir" --name other
ccm manager setup --name "Service Test" --dir "$dir/manager" --service
manager 20
ccm manager service status
ccm manager service status | grep -q "	installed	starts at login	running"
ccm manager | grep -q "starts at login, running"

# It ends: the service brings it back (after 15 seconds).
ccm manager stop
! ccm list | grep -q "Service-Test"
manager 60

# The service goes: the manager session goes with it, and nothing else.
ccm manager service off | grep -q "not installed"
! ccm list | grep -q "Service-Test"
ccm list | grep -q "^other"
echo "service: ok"
