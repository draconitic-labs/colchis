#!/bin/bash
# The GitHub Action in action.yml: checks the references in $FILES and fails on the results in $FAIL_ON.
set -euo pipefail
shopt -s nullglob
# macOS has a bash from 2007, which knows no **.
shopt -s globstar 2>/dev/null || true
if [ ! -x "$COLCHIS_BIN_DIR/colchis" ]; then
  curl -fsSL --retry 3 https://draconitic.com/colchis/install.sh | sh
fi
files=()
for f in $FILES; do
  [ -f "$f" ] && files+=("$f") || { echo "::error::There is no file $f"; exit 1; }
done
[ ${#files[@]} -gt 0 ] || { echo "::error::No file matches: ${FILES//$'\n'/ }"; exit 1; }
bad=0
for f in "${files[@]}"; do
  if ! "$COLCHIS_BIN_DIR/colchis" verify "$f" --json > "$RUNNER_TEMP/references.json" 2> "$RUNNER_TEMP/references.err"; then
    # One page of many may cite nothing. Anything else that goes wrong fails the job.
    grep -q "No sources found" "$RUNNER_TEMP/references.err" && [ ${#files[@]} -gt 1 ] && { echo "$f: no references"; continue; }
    cat "$RUNNER_TEMP/references.err"; exit 1
  fi
  # What the text and the indexes say goes into a log line and a table, so it must not break out of either.
  jq -r --arg f "$f" --arg on "$FAIL_ON" '
    ($on | ascii_downcase | split(",") | map(gsub("^\\s+|\\s+$"; ""))) as $on
    | def line: gsub("%"; "%25") | gsub("\r"; "%0D") | gsub("\n"; "%0A");
    .[] | select(.state != "found")
    | (if .state | IN($on[]) then "error" else "notice" end) + " file=\($f | line | gsub(":"; "%3A") | gsub(","; "%2C")),title=\(.state | ascii_upcase)::"
      + ([(if .label then "[\(.label)] " else "" end) + .said, .why, .title, .link] | map(select(. != null and . != "")) | join("\n") | line) | "::" + .' "$RUNNER_TEMP/references.json"
  jq -r --arg f "$f" '
    def cell: gsub("[\\r\\n]+"; " ") | gsub("&"; "&amp;") | gsub("<"; "&lt;") | gsub("(?<c>[|\\\\`*_\\[\\]])"; "\\\(.c)");
    "### \($f | cell)\n\n\(length) references: \([group_by(.state)[] | "\(length) \(.[0].state)"] | join(", "))\n",
    (map(select(.state != "found")) | if length > 0 then "| | Reference | Why |\n| --- | --- | --- |", (.[] | "| \(.state) | \(.label // "" | cell) \(.said | cell) | \(.why // "" | cell) \(.link // "") |") else empty end), ""' \
    "$RUNNER_TEMP/references.json" >> "$GITHUB_STEP_SUMMARY"
  n=$(jq --arg on "$FAIL_ON" '($on | ascii_downcase | split(",") | map(gsub("^\\s+|\\s+$"; ""))) as $on | map(select(.state | IN($on[]))) | length' "$RUNNER_TEMP/references.json")
  bad=$((bad + n))
  jq -r --arg f "$f" '"\($f): \(length) references, " + ([group_by(.state)[] | "\(length) \(.[0].state)"] | join(", "))' "$RUNNER_TEMP/references.json"
done
[ "$bad" = 0 ] || { echo "$bad to look at"; exit 1; }
