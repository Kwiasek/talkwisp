#!/bin/bash
# Opens the program with sample data in a virtual display, takes pictures and checks that it draws.
set -u
mkdir -p smoke
failed=0
for view in main settings profile; do
  data="$(mktemp -d)"
  echo '{"look":"green","language":"en"}' > "$data/settings.json"
  RUST_LOG=warn,gpui_platform_linux=info,gpui_renderer_wgpu=info TALKWISP_DATA="$data" TALKWISP_DEMO_VIEW=$view "$1" > "smoke/$view.txt" 2>&1 &
  pid=$!
  sleep 8
  window="$(xwininfo -root -tree | awk '/"Talkwisp"/{print $1; exit}')"
  if ! kill -0 "$pid" || [ -z "$window" ]; then
    cat "smoke/$view.txt"
    echo "$view: the program has closed or has no window"
    exit 1
  fi
  import -window root "smoke/$view-screen.png"
  xwd -silent -id "$window" | convert xwd:- "smoke/$view.png"
  colors="$(identify -format %k "smoke/$view.png")"
  echo "$view: $colors colors"
  [ "$colors" -gt 200 ] || failed=1
  kill "$pid"
  wait "$pid" 2>/dev/null
done
[ $failed = 0 ] || { cat smoke/main.txt; echo "The window is empty"; exit 1; }
