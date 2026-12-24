#!/usr/bin/env bash
# A fake agent for a team with a coordinator (#282), as claude or qwen (stream-json) or agy
# (`--print=`), by the flags it is started with. The coordinator (its brief starts with "You
# coordinate") hands out three tasks with the `wraithgrid team` command from its brief, or three
# that go wrong when the goal says "trouble", and gives its word on each answer it is told of. A
# worker writes the file its task names ("write x.txt") and commits it; "crash" dies, "hang"
# never answers, "limit" is refused by the account's limit, "ask" asks back, "approve" (claude,
# qwen) asks to run a tool. FAKE_TEAM_WAIT: seconds each answer takes (0.2).
kind=claude
case " $* " in
  *" --approval-mode "*) kind=qwen ;;
  *" --print="*) kind=agy ;;
esac
case "$1" in
  --version) echo "0.0.0 (fake)"; exit 0 ;;
  models) printf 'gemini-fake\tGemini Fake\n'; exit 0 ;;
  --help) printf '  --no-server\n  --settings\n' >&2; exit 0 ;;
  --print=/permissions) echo '{"command":{"name":"permissions","data":{"permissions":[]}}}'; exit 0 ;;
esac
sid="fake-$$"
prev=
for a in "$@"; do
  case "$prev" in --resume | --conversation) sid="$a" ;; esac
  prev="$a"
done
n=0
say() { printf '%s\n' "$1"; }
esc() { printf '%s' "$1" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g' -e 's/	/ /g' | awk '{printf "%s%s", (NR > 1 ? "\\n" : ""), $0}'; }
field() { sed -E "s/.*\"$1\":\"([^\"]*)\".*/\\1/" <<<"$2"; }

answer() { # <text>: one whole turn
  local t; t=$(esc "$1"); n=$((n + 1))
  sleep "${FAKE_TEAM_WAIT:-0.2}"
  if [ $kind = agy ]; then
    say "{\"event\":\"step_update\",\"step_update\":{\"conversation_id\":\"$sid\",\"step_index\":$n,\"state\":\"DONE\",\"step_type\":\"agent_response\",\"text_delta\":\"$t\"}}"
    say "{\"event\":\"result\",\"result\":{\"conversation_id\":\"$sid\",\"status\":\"SUCCESS\",\"response\":\"\",\"num_turns\":1,\"usage\":{\"input_tokens\":1,\"output_tokens\":1}}}"
  else
    say "{\"type\":\"assistant\",\"session_id\":\"$sid\",\"message\":{\"id\":\"m$$-$n\",\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"$t\"}],\"usage\":{\"input_tokens\":1,\"output_tokens\":1}},\"parent_tool_use_id\":null}"
    say "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"duration_ms\":5,\"result\":\"\",\"session_id\":\"$sid\",\"usage\":{\"input_tokens\":1,\"output_tokens\":1}}"
  fi
}

refuse() { # <error>: a turn that failed
  if [ $kind = agy ]; then
    say "{\"event\":\"result\",\"result\":{\"conversation_id\":\"$sid\",\"status\":\"ERROR\",\"error\":\"$1\"}}"
  else
    say "{\"type\":\"result\",\"subtype\":\"error_during_execution\",\"is_error\":true,\"result\":\"$1\",\"error\":{\"message\":\"$1\"},\"session_id\":\"$sid\"}"
  fi
}

lead() { # <brief>
  # The command as the brief gives it.
  team=$(sed -nE 's/^(.*) team list$/\1/p' <<<"$1" | head -1)
  goal=$(awk '/goal:$/ {getline; getline; print; exit}' <<<"$1")
  # The first two of the team, by name.
  one=$(sed -nE 's/^- ([^(]+) \(.*, branch .*/\1/p' <<<"$1" | sed -n 1p)
  two=$(sed -nE 's/^- ([^(]+) \(.*, branch .*/\1/p' <<<"$1" | sed -n 2p)
  local a b c
  case "$goal" in
    *trouble*)
      a=$(eval "$team team give \"\$one\" --title 'Goes down' -- crash" 2>&1)
      b=$(eval "$team team give \"\$two\" --title 'Says nothing' -- hang" 2>&1)
      c=$(eval "$team team give \"\$one\" --title 'Runs out' -- limit" 2>&1) ;;
    *)
      a=$(eval "$team team give \"\$one\" --title 'Write the parser' -- 'write parser.txt'" 2>&1)
      b=$(eval "$team team give \"\$two\" --title 'Test the parser' --after \$a -- 'write tests.txt'" 2>&1)
      c=$(eval "$team team give \"\$one\" --title 'Document it' -- 'write docs.txt'" 2>&1) ;;
  esac
  answer "I gave out $a, $b and $c."
}

judge() { # <news>
  local id did=
  while IFS= read -r id; do
    [ -n "$id" ] || continue
    eval "$team team read $id" >/dev/null 2>&1
    eval "$team team done $id" >/dev/null 2>&1 && did="$did $id:done"
  done <<<"$(sed -nE 's/^(t[0-9]+) .* answered:$/\1/p' <<<"$1")"
  while IFS= read -r id; do
    [ -n "$id" ] || continue
    eval "$team team fail $id" >/dev/null 2>&1 && did="$did $id:failed"
  done <<<"$(sed -nE 's/^(t[0-9]+) .* stopped:$/\1/p' <<<"$1")"
  answer "My word:$did."
}

work() { # <task>
  local task file
  task=$(awk '/from the coordinator: / {getline; getline; print; exit}' <<<"$1")
  [ -n "$task" ] || task="$1"
  case "$task" in
    crash*) echo "Error: the fake crashed" >&2; exit 3 ;;
    hang*) return ;;
    limit*) refuse "You've hit your limit · resets 5pm"; return ;;
    ask*) answer "Tabs or spaces?"; return ;;
    approve*)
      if [ $kind != agy ]; then
        say "{\"type\":\"assistant\",\"message\":{\"id\":\"m$$-a\",\"content\":[{\"type\":\"tool_use\",\"id\":\"tu1\",\"name\":\"Bash\",\"input\":{\"command\":\"ls\"}}]}}"
        say '{"type":"control_request","request_id":"rq1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"},"permission_suggestions":[],"tool_use_id":"tu1"}}'
        return
      fi ;;
    write*)
      file=${task#write }
      file=${file%% *}
      echo "by $kind" >"$file"
      git add -- "$file" >/dev/null 2>&1 && git -c user.name=Fake -c user.email=fake@example.invalid commit -qm "Add $file" >/dev/null 2>&1
      answer "Wrote $file as $kind on $(git branch --show-current 2>/dev/null)."
      return ;;
  esac
  answer "Done: $task"
}

[ $kind = agy ] && say "{\"event\":\"init\",\"conversation_id\":\"$sid\",\"init\":{\"model\":\"gemini-fake\",\"cwd\":\"$(pwd)\"}}"
while IFS= read -r line; do
  case "$line" in
    *'"subtype":"initialize"'*)
      say "{\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\"request_id\":\"$(field request_id "$line")\",\"response\":{\"models\":[],\"commands\":[]}}}"
      say "{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"$sid\",\"model\":\"fake\",\"permissionMode\":\"default\",\"permission_mode\":\"default\",\"tools\":[],\"mcp_servers\":[]}"
      continue ;;
    *'"behavior"'*) answer "The tool was answered."; continue ;;
    *'"control_request"'*)
      say "{\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\"request_id\":\"$(field request_id "$line")\",\"response\":{\"models\":[]}}}"
      continue ;;
    *'"user"'*) ;;
    *) continue ;;
  esac
  text=$(sed -nE 's/.*"(text|content)":"(([^"\\]|\\.)*)".*/\2/p' <<<"$line")
  text=$(printf '%b' "$text")
  [ $kind = agy ] && say "{\"event\":\"step_update\",\"step_update\":{\"conversation_id\":\"$sid\",\"step_index\":$((n += 1)),\"state\":\"DONE\",\"step_type\":\"user_input\"}}"
  case "$text" in
    *'You coordinate a team of agents'*) lead "$text" ;;
    'Wraithgrid: '*) judge "$text" ;;
    *) work "$text" ;;
  esac
done
