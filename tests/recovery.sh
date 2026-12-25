#!/bin/sh
# Ends sessions in every way they can end and checks which of them are remembered: the ones the
# user did not end himself. No Claude Code is needed: a script stands in for it that notes itself
# in the list of running sessions, as the real one does.
#
#   tests/recovery.sh [path/to/cc-manager] [tmux socket name] [cases]
#
# Every case has tmux servers, a state directory and a configuration of its own. They run at the
# same time: it takes ten seconds until a session that is missing counts as lost.
set -eu

bin=${1:-target/release/cc-manager}
socket=${2:-ccm-recovery}
case $bin in /*) ;; *) bin=$PWD/$bin ;; esac
# The real path: on macOS the temporary directory is reached through a link.
top=$(cd "$(mktemp -d)" && pwd -P)
unset TMUX TMUX_PANE

# What Claude Code does with a session, as far as it can be seen from outside: an entry in
# `sessions` while it runs, which it takes away when it ends in order, a conversation in
# `projects`, status 0 when the user quits and 128 + signal when it is told to end.
cat > "$top/claude" <<'END'
#!/bin/sh
fresh() { cat /proc/sys/kernel/random/uuid 2>/dev/null || uuidgen | tr A-Z a-z; }
id= name=
while [ $# -gt 0 ]; do
  case $1 in
    --resume) id=$2; shift ;;
    --name) name=$2; shift ;;
  esac
  shift
done
[ -n "$id" ] || id=$(fresh)
entry=$CLAUDE_CONFIG_DIR/sessions/$$.json
started=$(date +%s)000
start=$(sed 's/.*) //' /proc/$$/stat 2>/dev/null | cut -d' ' -f20)
begin() {
  talk=$CLAUDE_CONFIG_DIR/projects/$(printf %s "$PWD" | sed 's/[^a-zA-Z0-9]/-/g')
  mkdir -p "$talk" "${entry%/*}"
  echo '{}' >> "$talk/$id.jsonl"
  printf '{"pid":%s,"sessionId":"%s","cwd":"%s","startedAt":%s,"procStart":%s,"kind":"interactive","status":"idle","name":"%s","nameSource":"user"}' \
    $$ "$id" "$PWD" "$started" "$([ -n "$start" ] && echo "\"$start\"" || echo null)" "$name" > "$entry.part"
  mv "$entry.part" "$entry"
}
# It takes its time, as the real one does, and is still listed for a part of it.
leave() { sleep 0.6; rm -f "$entry"; sleep 0.3; exit "$1"; }
trap 'leave 143' TERM
trap 'leave 129' HUP
begin
while read -r line; do
  case $line in
    exit) leave 0 ;;
    clear) id=$(fresh); begin ;;
  esac
done
leave 129
END
chmod +x "$top/claude"

# A case: its own directories, sockets and configuration. The watcher looks twice a second.
setup() {
  dir=$top/$1
  own=$socket-$1
  mkdir -p "$dir/a" "$dir/b" "$dir/c"
  export XDG_STATE_HOME="$dir/state" XDG_CACHE_HOME="$dir/cache" CLAUDE_CONFIG_DIR="$dir/claude"
  list=$dir/state/cc-manager/sessions.json
  printf 'claude_bin = "%s"\nsocket_name = "%s"\noauth_usage = false\nrefresh_ms = 500\n[notify]\nenabled = false\n' \
    "$top/claude" "$own" > "$dir/config.toml"
  watcher=
  trap 'watch_off; server_off "$own"; server_off "$own-other"' EXIT
  watch_on
}
ccm() { "$bin" --config "$dir/config.toml" "$@"; }
watch_on() { "$bin" --config "$dir/config.toml" watch & watcher=$!; }
watch_off() { [ -z "$watcher" ] || { kill "$watcher" 2>/dev/null; wait "$watcher" 2>/dev/null; watcher=; } || true; }
server_off() { tmux -L "$1" kill-server 2>/dev/null || true; }
# The server gets no chance to do anything, as in a crash.
crash() { kill -9 "$(tmux -L "$own" display-message -p '#{pid}')"; }
program() { tmux -L "$own" list-panes -t "=$1:" -F '#{pane_pid}'; }
say() { ccm send "$1" "$2"; }

fail() { echo "$*"; [ ! -e "$list" ] || cat "$list"; exit 1; }
# is <what> <wanted> <command...>: waits until the output of the command is the wanted one.
is() {
  what=$1 wanted=$2; shift 2
  tries=0
  while got=$("$@" 2>&1 | tr '\n' ' '); [ "${got% }" != "$wanted" ]; do
    tries=$((tries + 1))
    [ $tries -lt 60 ] || fail "$what: '$got' instead of '$wanted'"
    sleep 0.25
  done
}
# The names under "open" or "lost" in the saved list, and all the ids in it.
saved() {
  awk -v part="\"$1\":" '$1 ~ /^"(open|lost|ended)":$/ { on = $1 == part }
    on && $1 == "\"name\":" { gsub(/[",]/, "", $2); print $2 }' "$list"
}
labels() { sed -n 's/.*"label": "\(.*\)".*/\1/p' "$list"; }
ids() { sed -n 's/.*"session_id": "\(.*\)".*/\1/p' "$list" | sort; }
running() { ccm list --json | sed -n 's/^    "name": "\(.*\)",/\1/p'; }
lost() { ccm restore --list | cut -f1; }
begin_three() {
  for name in a b c; do ccm new "$dir/$name" --name "$name" --fresh > /dev/null; done
  is "three sessions are noted" "a b c" saved open
}

# The sessions get their signal one after another while the watcher looks, then the tmux server
# goes, then the computer. That is what a restart does.
shutdown_case() {
  setup shutdown
  begin_three
  ccm move c first
  is "the order of the tabs is noted" "c a b" saved open
  before=$(ids)
  for name in a c b; do kill -TERM "$(program "$name")"; sleep 1; done
  is "they are noted when they have ended" "c a b" saved open
  server_off "$own"
  watch_off
  # Another boot, and one more, before anybody asks for them.
  for boot in one two; do
    sed "s/\"boot\": \".*\"/\"boot\": \"$boot\"/" "$list" > "$list.new" && mv "$list.new" "$list"
    is "they are lost after boot $boot" "c a b" lost
  done
  ccm restore | grep -q "brought back 3 sessions" || fail "restore"
  is "all are back in their order" "c a b" running
  [ "$(ids)" = "$before" ] || fail "they are not on the conversations they had"
  is "nothing is lost any more" "" saved lost
}

# The tmux server is told to end while it still has something to do: whatever it answers until it
# is gone, it does not say that the user has closed the sessions.
farewell_case() {
  setup farewell
  begin_three
  tmux -L "$own" run-shell -b "sleep 4"
  kill -TERM "$(tmux -L "$own" display-message -p '#{pid}')"
  sleep 2
  is "they are lost, not closed" "a b c" lost
}

# tmux crashes, and crashes again right after the sessions were brought back.
crash_case() {
  setup crash
  begin_three
  ccm move c first
  ccm rename a first
  is "the order of the tabs is noted" "c a b" saved open
  is "the name of the tab is noted" "first" labels
  before=$(ids)
  crash
  ccm restore | grep -q "brought back 3 sessions" || fail "restore"
  crash
  is "a second crash loses none, and no name or place" "c first b" lost
  [ "$(ids)" = "$before" ] || fail "other conversations"
  # One by its name, and one forgotten; the third stays remembered.
  ccm restore b > /dev/null
  is "only b runs" "b" running
  ccm restore --forget c | grep -q "forgot 1" || fail "forget"
  is "only a is left" "first" lost
  # Its directory is away for now.
  mv "$dir/a" "$dir/away"
  if ccm restore > "$dir/out" 2>&1; then fail "restore without a directory"; fi
  grep -q "its directory is gone" "$dir/out" || fail "no reason given"
  is "it stays remembered" "first" lost
  mv "$dir/away" "$dir/a"
  ccm restore > /dev/null
  is "both run" "b first" running
  # The list itself is damaged: it is made anew from what runs.
  : > "$list"
  is "the list is there again" "b first" saved open
  [ -e "$list.bad" ] || fail "the damaged list was thrown away"
}

# The user ends sessions himself, the last one too.
quit_case() {
  setup quit
  begin_three
  say b exit
  is "quitting inside closes a session" "a c" saved open
  before=$(ids)
  say a clear
  sleep 2
  is "another conversation takes the place" "a c" saved open
  [ "$(ids)" != "$before" ] || fail "the old conversation is still noted"
  ccm close c
  is "closing closes" "a" saved open
  say a exit
  is "quitting the last one closes it" "" saved open
  is "nothing is lost" "" saved lost
  ccm restore | grep -q "every session that was not closed is running" || fail "restore"
  if tmux -L "$own" list-sessions 2>/dev/null; then fail "an empty tmux server is left"; fi
  ccm new "$dir/a" --name last > /dev/null
  is "a new one is noted" "last" saved open
  ccm close last
  is "closing the last one closes it" "" saved open
  sleep 11
  is "nothing is lost later either" "" saved lost
  # A program that is killed keeps its tab, and gets its conversation back in it.
  ccm new "$dir/b" --name killed --fresh > /dev/null
  is "it is noted" "killed" saved open
  before=$(ids)
  kill -9 "$(program killed)"
  sleep 2
  ccm list | grep -q "killed.*failed" || fail "it does not show as failed"
  is "it is noted all the same" "killed" saved open
  ccm restore | grep -q "brought back 1 session" || fail "restore of a failed one"
  sleep 1
  ccm list | grep -q "killed.*idle.*managed:killed$\|killed.*idle.*managed:killed " || fail "it does not run"
  [ "$(ids)" = "$before" ] || fail "it has another conversation"
}

# Sessions in terminals of their own; a second tmux server stands in for them.
elsewhere_case() {
  setup elsewhere
  other="tmux -L $own-other -f /dev/null"
  for name in a b c; do
    $other new-session -d -s "$name" -c "$dir/$name" sh
    $other send-keys -t "=$name:" "$top/claude --name $name" Enter
  done
  is "all are noted" "a b c" saved open
  before=$(ids)
  ccm take-over c > /dev/null
  $other send-keys -t "=a:" exit Enter
  sleep 13
  is "the one that was quit is forgotten, the one that moved is not" "b c" saved open
  $other kill-server
  is "the one whose terminal went is remembered" "b" lost
  ccm restore > /dev/null
  sleep 1
  ccm list | grep -c "managed:[bc]" | grep -q 2 || fail "they do not both run in the manager"
  echo "$before" | grep -q "$(ids | head -1)" || fail "another conversation"
}

status=0
jobs=
for case in ${3:-shutdown farewell crash quit elsewhere}; do
  (set -eu; "${case}_case") > "$top/$case.log" 2>&1 &
  jobs="$jobs $case:$!"
done
for job in $jobs; do
  if wait "${job#*:}"; then
    echo "${job%:*}: ok"
  else
    status=1
    echo "${job%:*}: failed"
    cat "$top/${job%:*}.log"
  fi
done
rm -rf "$top"
[ $status = 0 ] && echo "recovery: ok"
exit $status
