#!/bin/sh
# What Clawdy costs in each state: CPU time, wake-ups, energy and memory (rusage.py), one line
# a state. Run on a quiet Mac (no builds, no other Claude sessions: their hook events count).
# The bundle, not the bare binary: only the bundle reads the user's settings (the theme).
# It starts and stops Clawdy itself (quit a running one first), opens TextEdit in full screen
# for the last two states and moves the mouse once. The theme is set to Default for the run
# and the setting is put back.
#
# usage: tools/mac/measure.sh <label> <path to Clawdy.app> [settle s] [measure s]
#        ONLY=desk or ONLY=full runs one half.
set -u
here=$(cd "$(dirname "$0")" && pwd)
label=$1; bin=$2/Contents/MacOS/Clawdy; settle=${3:-20}; secs=${4:-40}
tmp=$(mktemp -d)
swiftc -O "$here/move.swift" -o "$tmp/move" 2>/dev/null || { echo "swiftc failed"; exit 1; }
domain=io.github.byun1u.clawdy
theme=$(defaults read $domain theme 2>/dev/null || true)
defaults write $domain theme default
restore() {
  if [ -n "$theme" ]; then defaults write $domain theme "$theme"; else defaults delete $domain theme; fi
  rm -r "$tmp"
}
trap restore EXIT

start() { # start <env or -> <args...>: starts the app, leaves its pid in $pid
  envv=$1; shift
  if [ "$envv" = "-" ]; then "$bin" "$@" 2>/dev/null & else env "$envv" "$bin" "$@" 2>/dev/null & fi
  pid=$!
}
measure() { # measure <name>
  if kill -0 $pid 2>/dev/null; then python3 "$here/rusage.py" $pid "$secs" "$label $1"
  else echo "$label $1: the app exited (is another Clawdy running?)"; fi
  kill $pid 2>/dev/null; wait $pid 2>/dev/null
  sleep 1
}
one() { name=$1; shift; start "$@"; sleep "$settle"; measure "$name"; }
# an app's own full-screen Space, the mouse still in the middle: the app starts on the desktop
# (as it does at login), then the app in front goes full screen
full() {
  name=$1; shift; start "$@"; sleep 10
  osascript -e 'tell application "TextEdit" to activate' -e 'delay 0.8' \
    -e 'tell application "TextEdit" to make new document' -e 'delay 0.5' \
    -e 'tell application "System Events" to tell process "TextEdit" to set value of attribute "AXFullScreen" of window 1 to true' >/dev/null 2>&1
  sleep 3
  "$tmp/move" 700 450 --steps 2 --ms 8 >/dev/null
  sleep "$settle"; measure "$name"
  osascript -e 'tell application "System Events" to tell process "TextEdit" to set value of attribute "AXFullScreen" of window 1 to false' -e 'delay 1.5' \
    -e 'tell application "TextEdit" to close every document saving no' -e 'tell application "TextEdit" to quit' >/dev/null 2>&1
  sleep 2
}
if [ "${ONLY:-all}" != "full" ]; then
  one "panel sleep default"  - --place topbar --state sleep
  one "panel typing default" - --place topbar --state working
  one "panel sleep New Year" - --place topbar --state sleep --new-year
  one "item sleep default"   CLAWDY_NO_AX=1 --place topbar --state sleep
  one "dock sleep default"   - --place dock --state sleep
fi
if [ "${ONLY:-all}" != "desk" ]; then
  full "panel full screen, mouse still" - --place topbar --state sleep
  full "item full screen, mouse still"  CLAWDY_NO_AX=1 --place topbar --state sleep
fi
