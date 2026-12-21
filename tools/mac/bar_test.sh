#!/bin/sh
# The pet's copy against the menu bar of a full-screen app (docs/macos.md §1.1): puts the mouse
# at the screen's top edge and away again <n> times over a full-screen TextEdit, records the
# top of the screen at 60 fps and reads the recording frame by frame (frames.py: ffmpeg, numpy),
# with the app's own log beside it. Quit a running Clawdy first; needs Screen Recording and
# Accessibility for the terminal. A display without a notch, 2 px per point.
#
# usage: tools/mac/bar_test.sh <path to Clawdy.app> [n] [python with numpy]
set -u
here=$(cd "$(dirname "$0")" && pwd)
bin=$1/Contents/MacOS/Clawdy; n=${2:-8}; py=${3:-python3}
tmp=$(mktemp -d)
swiftc -O "$here/move.swift" -o "$tmp/move" 2>/dev/null || { echo "swiftc failed"; exit 1; }
width=$(osascript -e 'tell application "Finder" to get item 3 of (get bounds of window of desktop)')
CLAWDY_LOG=1 "$bin" --place topbar --state working 2>"$tmp/app.log" &
pid=$!
sleep 9
osascript -e 'tell application "TextEdit" to activate' -e 'delay 0.8' \
  -e 'tell application "TextEdit" to make new document' -e 'delay 0.5' \
  -e 'tell application "System Events" to tell process "TextEdit" to set value of attribute "AXFullScreen" of window 1 to true' >/dev/null 2>&1
sleep 4
"$tmp/move" 700 400 --steps 1 --ms 8 >/dev/null; sleep 1
screencapture -x -v -V $((n * 3 + 4)) -R0,0,"$width",150 "$tmp/bar.mov" &
rec=$!
sleep 2.5
i=0
while [ $i -lt "$n" ]; do
  "$tmp/move" 700 0 --steps 1 --ms 8 | grep "^at" | sed 's/^/top   /'; sleep 1.4
  "$tmp/move" 700 400 --steps 1 --ms 8 | grep "^at" | sed 's/^/leave /'; sleep 1.3
  i=$((i + 1))
done > "$tmp/moves"
wait $rec
kill $pid 2>/dev/null
osascript -e 'tell application "System Events" to tell process "TextEdit" to set value of attribute "AXFullScreen" of window 1 to false' -e 'delay 1.5' \
  -e 'tell application "TextEdit" to close every document saving no' -e 'tell application "TextEdit" to quit' >/dev/null 2>&1
echo "the app's log (seconds of the wall clock, as the mouse's times below):"
grep "top edge\|left the menu bar\|menu bar over" "$tmp/app.log" | cut -c1-110
cat "$tmp/moves"
"$py" "$here/frames.py" "$tmp/bar.mov"
echo "the recording: $tmp/bar.mov"
