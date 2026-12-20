#!/usr/bin/env bash
# Fails when a tracked source file is longer than AGENTS.md allows: 500 lines,
# or 700 for an integration test file (crates/*/tests/, web/e2e/). Generated
# code is exempt. Runs from the repository root.
set -euo pipefail

limit_for() {
  case "$1" in
    web/src/api/gen/*) echo 0 ;;
    crates/*/tests/* | web/e2e/*) echo 700 ;;
    *) echo 500 ;;
  esac
}

failed=0
while IFS= read -r -d '' file; do
  limit=$(limit_for "$file")
  [ "$limit" -eq 0 ] && continue
  # A tracked file deleted in the working tree has no length to check.
  [ -f "$file" ] || continue
  lines=$(wc -l < "$file")
  if [ "$lines" -gt "$limit" ]; then
    echo "$file: $lines lines (limit $limit); split it by responsibility" >&2
    failed=1
  fi
done < <(git ls-files -z -- '*.rs' '*.ts' '*.tsx' '*.mjs' '*.sh' '*.css')

exit "$failed"
