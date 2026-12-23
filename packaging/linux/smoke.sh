#!/bin/bash
# Opens the program with sample data in a virtual display, takes pictures and checks that it draws.
set -u
mkdir -p smoke
failed=0
for view in main settings profile; do
  data="$(mktemp -d)"
  echo '{"look":"green","language":"en"}' > "$data/settings.json"
  RUST_LOG=warn TALKWISP_DATA="$data" TALKWISP_DEMO_VIEW=$view "$1" > "smoke/$view.txt" 2>&1 &
  pid=$!
  # A busy machine may need several seconds just to start the software graphics driver.
  colors=0
  for try in $(seq 20); do
    sleep 2
    if ! kill -0 "$pid"; then
      cat "smoke/$view.txt"
      echo "$view: the program has closed"
      exit 1
    fi
    window="$(xwininfo -root -tree | awk '/"Talkwisp"/{print $1; exit}')"
    [ -n "$window" ] || continue
    # The window cannot be photographed before it is shown.
    xwd -silent -id "$window" 2>/dev/null | convert xwd:- "smoke/$view.png" 2>/dev/null || continue
    colors="$(identify -format %k "smoke/$view.png")"
    [ "$colors" -gt 200 ] && break
  done
  echo "$view: $colors colors after $((try * 2)) s"
  [ "$colors" -gt 200 ] || failed=1
  # It also has to stay open.
  sleep 3
  if ! kill -0 "$pid"; then
    cat "smoke/$view.txt"
    echo "$view: the program has closed"
    exit 1
  fi
  kill "$pid"
  wait "$pid" 2>/dev/null
done
[ $failed = 0 ] || { cat smoke/main.txt; echo "The window is empty"; exit 1; }
