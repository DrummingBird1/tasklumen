#!/usr/bin/env bash
# Prints the section of CHANGELOG.md for a version, without its heading: the notes of its release.
# Fails if there is no such section or it is empty.
set -euo pipefail

version="${1:?usage: release-notes.sh <version>}"
notes=$(awk -v heading="## [$version]" '
  index($0, heading) == 1 { inside = 1; next }
  inside && /^## \[/ { exit }
  inside { print }
' CHANGELOG.md)

if [ -z "$(printf '%s' "$notes" | tr -d '[:space:]')" ]; then
  echo "::error::CHANGELOG.md has no section \"## [$version]\", or it is empty." >&2
  exit 1
fi
printf '%s\n' "$notes"
