#!/bin/bash
# Opens the program with sample data in a virtual display and takes a picture of it.
set -u
mkdir -p smoke
TALKWISP_DATA="$(mktemp -d)" LANG=en_US.UTF-8 "$1" > smoke/log.txt 2>&1 &
pid=$!
sleep 12
import -window root smoke/window.png
xwininfo -root -tree > smoke/windows.txt
if ! kill -0 "$pid"; then
  cat smoke/log.txt
  echo "The program has closed"
  exit 1
fi
kill "$pid"
cat smoke/log.txt
grep -q '"Talkwisp"' smoke/windows.txt || { cat smoke/windows.txt; echo "No window"; exit 1; }
