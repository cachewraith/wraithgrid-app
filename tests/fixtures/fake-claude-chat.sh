#!/usr/bin/env bash
# Stand-in for `claude -p --input-format stream-json --output-format stream-json …` in E2E
# tests of the chat view: the protocol shapes of app-rs/crates/chat/tests/fixtures/claude-chat.ndjson, scripted.
# "run it" asks to run a Bash tool and waits for the approval; "ask me" asks two questions
# (AskUserQuestion) and says what was picked; "in background" starts a Bash
# job that outlives the turn and reports back 2s later (claude-background.ndjson's shapes);
# "edit files" changes the folder like an agent's turn (#170: a.txt edited, b.txt deleted,
# new.bin written, notes.txt edited); "long chat" reports a context near the window, and
# "Save what this chat learned" (its `wraithgrid-memory` block) answers with three bullets;
# anything else is echoed back.
sid=fake-new
model=default
effort=auto
mode=default
bypass=no
prev=
for a in "$@"; do
  [ "$a" = "--allow-dangerously-skip-permissions" ] && bypass=yes
  [ "$prev" = "--resume" ] && sid="resumed-$a"
  [ "$prev" = "--model" ] && model="$a"
  [ "$prev" = "--effort" ] && effort="$a"
  [ "$prev" = "--permission-mode" ] && mode="$a"
  prev="$a"
done
# The initialize answer's shape, from real claude output (models trimmed to three).
efforts='["low","medium","high","xhigh","max"]'
models="[{\"value\":\"default\",\"displayName\":\"Default (recommended)\",\"description\":\"Opus 5.5 · Best for everyday, complex tasks\",\"supportsAutoMode\":true,\"supportsEffort\":true,\"supportedEffortLevels\":$efforts},{\"value\":\"sonnet\",\"displayName\":\"Sonnet 5.5\",\"description\":\"Most efficient for simpler tasks\",\"supportsEffort\":true,\"supportedEffortLevels\":$efforts},{\"value\":\"haiku\",\"displayName\":\"Haiku 5.5\",\"description\":\"Fastest for quick answers\",\"supportsEffort\":true,\"supportedEffortLevels\":$efforts}]"
# WG_FAKE_MODELS=many: a dozen, as claude offers with older models on (the picker's family tabs).
if [ "$WG_FAKE_MODELS" = many ]; then
  m() { printf '{"value":"%s","displayName":"%s","description":"%s","supportsEffort":true,"supportedEffortLevels":%s}' "$1" "$2" "$3" "$efforts"; }
  models="[{\"value\":\"default\",\"displayName\":\"Default (recommended)\",\"description\":\"Opus 5.5 · Best for everyday, complex tasks\",\"supportsAutoMode\":true,\"supportsEffort\":true,\"supportedEffortLevels\":$efforts},$(m opus 'Opus 5.5' 'Most capable'),$(m opus-5 'Opus 5' 'The previous Opus'),$(m opus-4-7 'Opus 4.7' 'Older'),$(m opus-4-5 'Opus 4.5' 'Older'),$(m sonnet 'Sonnet 5.5' 'Most efficient for simpler tasks'),$(m sonnet-5 'Sonnet 5' 'The previous Sonnet'),$(m sonnet-4-5 'Sonnet 4.5' 'Older'),$(m haiku 'Haiku 5.5' 'Fastest for quick answers'),$(m haiku-4-5 'Haiku 4.5' 'Older'),$(m opusplan 'opusplan' 'Opus in plan mode, else Sonnet')]"
fi
# Commands: a few of the initialize answer's real entries (claude 2.1.306), descriptions cut.
commands='[{"name":"product-management:brainstorm","description":"(product-management) Brainstorm a product idea, problem space, or strategic question with a sharp thinking partner","argumentHint":"<topic, problem, or idea to explore>"},{"name":"postman:api-testing","description":"(Postman) Use when testing an endpoint, running collection assertions, or checking real application traffic against an API contract. Reus...","argumentHint":"","aliases":["api-testing"]},{"name":"postman:api-mocking","description":"(Postman) Use when creating a stand-in backend from a collection or OpenAPI spec, testing failure scenarios, or sharing a Code Mock throu...","argumentHint":"","aliases":["api-mocking"]},{"name":"compact","description":"Free up context by summarizing the conversation so far","argumentHint":"<optional custom summarization instructions>","builtin":true},{"name":"clear","description":"Start a new session with empty context; previous session stays on disk (resumable with /resume)","argumentHint":"[name]","aliases":["reset","new"],"builtin":true},{"name":"doctor","description":"Health-check the user'\''s Claude Code setup and fix issues: diagnose installation health \u2014 what the `claude doctor` terminal diagnostics co...","argumentHint":"[prompt-audit [<path>]]","aliases":["checkup"],"builtin":true},{"name":"init","description":"Initialize a new CLAUDE.md file with codebase documentation","argumentHint":"","builtin":true},{"name":"model","description":"Set the AI model for Claude Code","argumentHint":"<model>","builtin":true},{"name":"security-review","description":"Complete a security review of the pending changes on the current branch","argumentHint":"","builtin":true}]'
n=0
say() { printf '%s\n' "$1"; }
field() { sed -E "s/.*\"$1\":\"([^\"]*)\".*/\\1/" <<<"$2"; }
# Limits and usage in the shapes real claude 2.1.306 sends (app-rs/crates/chat/tests/fixtures/claude-usage.ndjson).
result() {
  local now; now=$(date +%s)
  local five="${1:-0.42}"
  say "{\"type\":\"rate_limit_event\",\"rate_limit_info\":{\"status\":\"allowed\",\"unifiedWindows\":{\"five_hour\":{\"utilization\":$five,\"resetsAt\":$((now + 7800))},\"seven_day\":{\"utilization\":0.75,\"resetsAt\":$((now + 259200))}}},\"session_id\":\"$sid\"}"
  say "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"duration_ms\":1200,\"total_cost_usd\":0.0042,\"usage\":{\"input_tokens\":12,\"output_tokens\":340,\"cache_read_input_tokens\":${2:-9000},\"cache_creation_input_tokens\":1200},\"modelUsage\":{\"claude-opus-5-5\":{\"costUSD\":0.0042}},\"result\":\"\",\"session_id\":\"$sid\"}"
}
text() {
  n=$((n + 1))
  say "{\"type\":\"stream_event\",\"event\":{\"type\":\"message_start\",\"message\":{\"id\":\"m$n\"}},\"parent_tool_use_id\":null}"
  for part in "$@"; do
    say "{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"$part\"}},\"parent_tool_use_id\":null}"
    sleep 0.05
  done
  say "{\"type\":\"assistant\",\"message\":{\"id\":\"m$n\",\"content\":[{\"type\":\"text\",\"text\":\"(full copy)\"}]},\"parent_tool_use_id\":null}"
}
# Like real claude: the conversation is kept in the account's dir, per folder.
keep() {
  if [ -n "$CLAUDE_CONFIG_DIR" ]; then
    tdir="$CLAUDE_CONFIG_DIR/projects/$(pwd | sed 's/[^A-Za-z0-9]/-/g')"
    mkdir -p "$tdir" && printf '%s\n' "$line" >> "$tdir/$sid.jsonl"
  fi
}
while IFS= read -r line; do
  case "$line" in
    *'"subtype":"initialize"'*)
      say "{\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\"request_id\":\"$(field request_id "$line")\",\"response\":{\"commands\":$commands,\"models\":$models,\"account\":{\"email\":\"me@example.com\",\"subscriptionType\":\"Claude Pro\"}}}}"
      say "{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"$sid\",\"model\":\"fake-model\",\"permissionMode\":\"$mode\",\"terminal_slash_commands\":[\"doctor\"],\"cwd\":\"$(pwd)\"}" ;;
    *'"subtype":"set_model"'*)
      model=$(field model "$line")
      say "{\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\"request_id\":\"$(field request_id "$line")\"}}" ;;
    # As real claude 2.1.306: bypass is refused unless the session was allowed it.
    *'"subtype":"set_permission_mode"'*'"bypassPermissions"'*)
      if [ "$bypass" = no ]; then
        say "{\"type\":\"control_response\",\"response\":{\"subtype\":\"error\",\"request_id\":\"$(field request_id "$line")\",\"error\":\"Cannot set permission mode to bypassPermissions because the session was not launched with --dangerously-skip-permissions\",\"error_code\":\"bypass_not_launched\"}}"
      else
        mode=bypassPermissions
        say "{\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\"request_id\":\"$(field request_id "$line")\",\"response\":{\"mode\":\"$mode\"}}}"
        say "{\"type\":\"system\",\"subtype\":\"status\",\"status\":null,\"permissionMode\":\"$mode\",\"session_id\":\"$sid\"}"
      fi ;;
    # As real claude 2.1.306: an answer, then a status line with the mode in force.
    *'"subtype":"set_permission_mode"'*)
      mode=$(field mode "$line")
      say "{\"type\":\"control_response\",\"response\":{\"subtype\":\"success\",\"request_id\":\"$(field request_id "$line")\",\"response\":{\"mode\":\"$mode\"}}}"
      say "{\"type\":\"system\",\"subtype\":\"status\",\"status\":null,\"permissionMode\":\"$mode\",\"session_id\":\"$sid\"}" ;;
    *'"subtype":"interrupt"'*)
      say "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"[Request interrupted by user]\"}]},\"parent_tool_use_id\":null}"
      say "{\"type\":\"result\",\"subtype\":\"error_during_execution\",\"is_error\":true,\"session_id\":\"$sid\"}" ;;
    # AskUserQuestion (claude reads the picks from updatedInput.answers).
    *'"behavior":"allow"'*'"answers"'*)
      color=$(printf '%s' "$line" | grep -o '"Which color?":"[^"]*"' | cut -d'"' -f4)
      sizes=$(printf '%s' "$line" | grep -o '"Which sizes?":"[^"]*"' | cut -d'"' -f4)
      say "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"toolu_q\",\"content\":\"answered\"}]},\"parent_tool_use_id\":null}"
      text "You picked: $color; sizes $sizes" && result ;;
    *'"behavior":"allow"'*)
      say '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1","content":"build removed"}]},"parent_tool_use_id":null}'
      text "Ran it." && result ;;
    *'"behavior":"deny"'*)
      say '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1","content":"denied","is_error":true}]},"parent_tool_use_id":null}'
      text "Skipped it." && result ;;
    *'"type":"user"'*'ask me'*)
      say '{"type":"assistant","message":{"id":"mq","content":[{"type":"tool_use","id":"toolu_q","name":"AskUserQuestion","input":{"questions":[{"question":"Which color?","header":"Color","multiSelect":false,"options":[{"label":"Red","description":"Warm"},{"label":"Blue","description":"Cool"}]},{"question":"Which sizes?","header":"Sizes","multiSelect":true,"options":[{"label":"S","description":""},{"label":"M","description":""},{"label":"L","description":""}]}]}}]},"parent_tool_use_id":null}'
      say '{"type":"control_request","request_id":"req-q","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","display_name":"AskUserQuestion","input":{"questions":[{"question":"Which color?","header":"Color","multiSelect":false,"options":[{"label":"Red","description":"Warm"},{"label":"Blue","description":"Cool"}]},{"question":"Which sizes?","header":"Sizes","multiSelect":true,"options":[{"label":"S","description":""},{"label":"M","description":""},{"label":"L","description":""}]}]},"permission_suggestions":[],"tool_use_id":"toolu_q"}}' ;;
    *'"type":"user"'*'run it'*)
      say '{"type":"assistant","message":{"id":"mt","content":[{"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"rm -rf build","description":"Remove build"}}]},"parent_tool_use_id":null}'
      say '{"type":"control_request","request_id":"req-1","request":{"subtype":"can_use_tool","tool_name":"Bash","display_name":"Bash","input":{"command":"rm -rf build","description":"Remove build"},"permission_suggestions":[],"tool_use_id":"toolu_1"}}' ;;
    # A step whose whole command is long and many lines (its hover tip must fit the window).
    *'"type":"user"'*'long command'*)
      long='f=\"C:/Users/someone/.wraithgrid/accounts/work/projects/E--Work/2724e5ec-08ed-4b3d-a9d4-1523e592e2d5/tool-results/mcp-claude_ai_Task-list_tasks-1797323731148.txt\"; python -I -c \"\nimport json,sys\nd=json.load(open(sys.argv[1],encoding=\u0027utf-8\u0027))[\u0027data\u0027]\nfor c in d[\u0027columns\u0027]:\n  print(\u0027==\u0027,c[\u0027name\u0027].strip(),len(c[\u0027tasks\u0027]))\n  if c[\u0027slug\u0027]==\u0027done\u0027: continue\n  for t in c[\u0027tasks\u0027]:\n    print(f\u0027  SDT-{t[\u0027number\u0027]} [{t[\u0027priority\u0027]}] {t[\u0027title\u0027][:80]} | {t[\u0027assigneeName\u0027]} | due {(t[\u0027dueDate\u0027] or \u0027\u0027)[:10]}\u0027)\nprint(\u0027archived\u0027,len(d[\u0027archivedTasks\u0027]))\n\" \"$f\"'
      say "{\"type\":\"assistant\",\"message\":{\"id\":\"ml\",\"content\":[{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"Bash\",\"input\":{\"command\":\"$long\",\"description\":\"Summarize open tasks per column\"}}]},\"parent_tool_use_id\":null}"
      say "{\"type\":\"control_request\",\"request_id\":\"req-1\",\"request\":{\"subtype\":\"can_use_tool\",\"tool_name\":\"Bash\",\"display_name\":\"Bash\",\"input\":{\"command\":\"$long\",\"description\":\"Summarize open tasks per column\"},\"permission_suggestions\":[],\"tool_use_id\":\"toolu_1\"}}" ;;
    *'"type":"user"'*'in background'*)
      say '{"type":"assistant","message":{"id":"mb","content":[{"type":"tool_use","id":"toolu_bg","name":"Bash","input":{"command":"sleep 2 && echo done","description":"Wait two seconds","run_in_background":true}}]},"parent_tool_use_id":null}'
      say "{\"type\":\"system\",\"subtype\":\"background_tasks_changed\",\"tasks\":[{\"task_id\":\"bg1\",\"task_type\":\"local_bash\",\"description\":\"Wait two seconds\"}],\"session_id\":\"$sid\"}"
      say '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_bg","content":"Command running in background with ID: bg1."}]},"parent_tool_use_id":null}'
      text "Started it." && result
      (
        sleep 2
        say "{\"type\":\"system\",\"subtype\":\"task_notification\",\"task_id\":\"bg1\",\"tool_use_id\":\"toolu_bg\",\"status\":\"completed\",\"summary\":\"Background command \\\"Wait two seconds\\\" completed (exit code 0)\",\"session_id\":\"$sid\"}"
        say "{\"type\":\"system\",\"subtype\":\"background_tasks_changed\",\"tasks\":[],\"session_id\":\"$sid\"}"
        text "It finished." && result
      ) & ;;
    # Usage limits (#61): "nearly out" leaves this account at 97% of its 5-hour window; "over
    # limit" is refused like a real limit, but only for the account named "home".
    *'"type":"user"'*'nearly out'*)
      keep && text "Noted." && result 0.97 ;;
    *'"type":"user"'*'over limit'*)
      keep
      if [ "${CLAUDE_CONFIG_DIR##*/}" = "home" ]; then
        say "{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":true,\"duration_ms\":10,\"result\":\"Claude AI usage limit reached|$(( $(date +%s) + 3600 ))\",\"session_id\":\"$sid\"}"
      else
        text "Hello from fake claude: over limit (config ${CLAUDE_CONFIG_DIR})" && result
      fi ;;
    *'"type":"user"'*'scroll stream'*)
      parts=()
      for i in $(seq 1 120); do parts+=("Paragraph $i of the live answer. Reading earlier output must stay possible.\n\n"); done
      text "${parts[@]}" && result ;;
    # #178: an answer that streams for over two minutes, a word every 50 ms (chat-perf.spec.ts).
    *'"type":"user"'*'long stream'*)
      parts=()
      for i in $(seq 1 3000); do
        parts+=("word $i with **bold** and \`code\` ")
        [ $((i % 40)) = 0 ] && parts+=("\n\n")
      done
      text "${parts[@]}" && result ;;
    # #129: text, then a long silence while the next tool call is generated, then the tool.
    *'"type":"user"'*'template file'*)
      keep
      text "Now the HTML template (self-contained, no external dependencies):"
      sleep 3
      say '{"type":"assistant","message":{"id":"mw","content":[{"type":"tool_use","id":"toolu_w","name":"Write","input":{"file_path":"report.html","content":"<html></html>"}}]},"parent_tool_use_id":null}'
      say '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_w","content":"File created"}]},"parent_tool_use_id":null}'
      text "Wrote report.html." && result ;;
    *'"type":"user"'*'edit files'*)
      keep
      printf 'alpha, edited by the agent\n' > a.txt
      rm -f b.txt
      printf '\000\001\002\377\376\r\n\000' > new.bin
      printf 'notes, edited by the agent\n' > notes.txt
      say '{"type":"assistant","message":{"id":"me","content":[{"type":"tool_use","id":"toolu_e","name":"Edit","input":{"file_path":"a.txt","old_string":"alpha","new_string":"alpha, edited"}}]},"parent_tool_use_id":null}'
      say '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_e","content":"edited"}]},"parent_tool_use_id":null}'
      text "Edited 4 files." && result ;;
    # #181: seven steps (a leading cd, no description; one fails, one edits), then text.
    *'"type":"user"'*'many steps'*)
      keep
      here=$(pwd)
      step() {
        say "{\"type\":\"assistant\",\"message\":{\"id\":\"ms$1\",\"content\":[{\"type\":\"tool_use\",\"id\":\"toolu_s$n$1\",\"name\":\"$2\",\"input\":$3}]},\"parent_tool_use_id\":null}"
        sleep 0.25
        [ "$4" = wait ] && sleep 2.6
        say "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"toolu_s$n$1\",\"is_error\":${6:-false},\"content\":\"$5\"}]},\"parent_tool_use_id\":null}"
      }
      n=$((n + 1))
      step 1 Bash "{\"command\":\"cd $here && head -40 CHANGELOG.md\"}" - 'changes'
      step 2 Bash "{\"command\":\"cd $here && git log --oneline -8\"}" - '4be19c2 feat'
      step 3 Read "{\"file_path\":\"$here/src/app.ts\"}" - 'const a = 1'
      step 4 Bash "{\"command\":\"cd /srv/client/backend/database && psql -c x\"}" - 'ok'
      step 5 Bash "{\"command\":\"cd $here && bun test\"}" - 'Exit code 1\nrunning\nerror: expected 200, got 500' true
      step 6 Edit "{\"file_path\":\"$here/src/app.ts\",\"old_string\":\"a\\nb\\nc\",\"new_string\":\"a\\nx\\ny\\nc\"}" - 'edited'
      step 7 Bash "{\"command\":\"cd $here && bun test --again\"}" wait 'needle in the output'
      text "All seven are done." && result ;;
    # #178: thinking with nothing to show, until stopped (the Working line alone, measured).
    *'"type":"user"'*'think long'*) ;;
    *'"type":"user"'*'slow'*)
      text "Working" "." "." "." "." "." "." "." "." "." "." "." "." "." "." "." "." "." "." "." ;;
    # #183: a reply of its own, so the chat it starts gets its own name from it.
    # Project memory: "Save what this chat learned" gets a marked block of bullets.
    *'"type":"user"'*'wraithgrid-memory'*)
      keep
      text 'Durable facts for this folder:\n\n```wraithgrid-memory\n- Tests run with `bun test`; the API suite needs `PORT=4000`.\n- HTTP handlers live in src/api, one file per route.\n- Never edit generated files under src/gen.\n```' && result ;;
    # A long chat: the last call's context near the 200k window (the meter, Start fresh).
    *'"type":"user"'*'long chat'*)
      keep
      text "This chat has grown long." && result 0.42 155000 ;;
    *'"type":"user"'*'"content":"fresh"'*)
      keep
      text "Starting fresh in session ${sid}." && result ;;
    *'"type":"user"'*)
      keep
      text "Hello from **fake** claude: " "$(field content "$line")" " (config ${CLAUDE_CONFIG_DIR}, session ${sid}, model ${model}, effort ${effort}, mode ${mode})" && result ;;
  esac
done
