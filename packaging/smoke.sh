#!/bin/bash
# Starts the packaged app with an empty data folder and checks that it opens and stays open.
# Usage: smoke.sh <program> <screenshot command...>; the file name is added to the command.
set -euo pipefail
program=$1
shift
export HEXANOTES_DATA_DIR
HEXANOTES_DATA_DIR=$(mktemp -d)/data
"$program" &
pid=$!
sleep "${SMOKE_WAIT:-12}"
mkdir -p dist/screenshots
"$@" "dist/screenshots/$(uname -s).png" || echo "no screenshot"
kill -0 $pid || { echo "the app closed by itself"; exit 1; }
# If OpenGL fails, the app starts itself again and the first process ends.
ls -l "$HEXANOTES_DATA_DIR"
test -s "$HEXANOTES_DATA_DIR/notes.db"
kill $pid
echo "started fine"
