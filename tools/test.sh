#!/bin/bash
# Every test of the workspace, side by side: the long ones play in a simulated game and mostly
# wait for its time to pass. Takes as long as the longest, about two minutes instead of eight.
# What there is to run comes from cargo itself, so no test can be forgotten here.
set -euo pipefail
cd "$(dirname "$0")/.."
said=$(mktemp -d); trap 'rm -rf "$said"' EXIT
cargo test --workspace --no-run --message-format=json-render-diagnostics "$@" > "$said/built.json"
jq -r 'select(.profile.test == true and .executable != null) | [.target.name, .executable, .manifest_path] | @tsv' "$said/built.json" > "$said/programs"
[ -s "$said/programs" ] || { echo "cargo named no tests" >&2; exit 1; }
runs=()
while IFS=$'\t' read -r name program manifest; do
  log="$said/${#runs[@]}"
  (cd "$(dirname "$manifest")" && exec "$program") > "$log" 2>&1 < /dev/null &
  runs+=("$! $log $name")
done < "$said/programs"
cargo test --workspace --doc "$@" > "$said/doc" 2>&1 < /dev/null & runs+=("$! $said/doc doc-tests")
bad=0
for run in "${runs[@]}"; do
  read -r pid log name <<< "$run"
  if wait "$pid"; then echo "ok      $name: $(grep '^test result' "$log" | cut -d' ' -f3- | tr '\n' ' ')"; else bad=1; echo "FAILED  $name"; cat "$log"; fi
done
exit $bad
