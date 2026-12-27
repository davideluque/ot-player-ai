#!/bin/bash
# Every test of the workspace, side by side: the long ones play in a simulated game and mostly
# wait for its time to pass. Takes as long as the longest, about two minutes instead of eight.
# What there is to run comes from cargo itself, so no test can be forgotten here.
set -euo pipefail
[ $# = 0 ] || { echo "runs every test and takes no arguments; for one part of it: cargo test" >&2; exit 2; }
cd "$(dirname "$0")/.."
said=$(mktemp -d); trap 'exit 130' INT TERM
trap 'kill $(jobs -p) 2>/dev/null || true; wait || true; rm -rf "$said"' EXIT

# run NAME FOLDER PROGRAM...   says how it went as soon as it is over, and everything if it failed
run() {
  local log="$said/$BASHPID" program
  (cd "$2" && exec "${@:3}") > "$log" 2>&1 < /dev/null & program=$!
  trap 'kill $program 2>/dev/null' TERM
  if wait $program; then
    echo "ok      $1: $(grep '^test result' "$log" | cut -d' ' -f3- | tr '\n' ' ')"
  else
    printf '%s\n' "FAILED  $1" "$(cat "$log")"
    return 1
  fi
}

cargo test --workspace --no-run --message-format=json-render-diagnostics > "$said/built.json"
jq -r 'select(.profile.test == true and .executable != null) | [.target.name, .manifest_path, .executable] | @tsv' \
  "$said/built.json" > "$said/programs"
[ -s "$said/programs" ] || { echo "cargo named no tests" >&2; exit 1; }
while IFS=$'\t' read -r name manifest program; do
  run "$name" "$(dirname "$manifest")" "$program" &
done < "$said/programs"
run doc-tests . cargo test --workspace --doc &
failed=0
for one in $(jobs -p); do wait "$one" || failed=1; done
exit $failed
