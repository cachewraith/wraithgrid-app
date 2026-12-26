#!/usr/bin/env bash
# The app was called Wraithgrid until 2026-12, and an installed one updates itself from the release
# file with that name. This puts each package beside itself under the old name (a hard link).
# Drop it once nobody updates from 2.x any more.
# Usage: old-names.sh <dist dir> <version>
set -euo pipefail
cd "$1"
for f in [Bb]eekumi-*"$2"*; do
  old=${f/#beekumi-/wraithgrid-}
  old=${old/#Beekumi-/Wraithgrid-}
  ln -f "$f" "$old" 2>/dev/null || cp -f "$f" "$old"
done
