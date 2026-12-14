#!/usr/bin/env bash
# Stand-in for claude that logs what Wraithgrid passed it, then runs fake-claude.sh: each
# start's argv and, behind `--append-system-prompt-file`, the project memory file's text.
# Log: $WG_FAKE_ARGV_LOG, else ~/fake-claude-argv.log (a scratch HOME in headless runs).
log="${WG_FAKE_ARGV_LOG:-$HOME/fake-claude-argv.log}"
{
  printf 'argv:'
  printf ' %q' "$@"
  printf '\n'
  prev=
  for a in "$@"; do
    if [ "$prev" = "--append-system-prompt-file" ]; then
      echo "memory-file: $a"
      sed 's/^/  | /' "$a"
    fi
    prev="$a"
  done
} >>"$log"
exec "$(dirname "$0")/fake-claude.sh" "$@"
