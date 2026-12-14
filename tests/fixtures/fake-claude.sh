#!/usr/bin/env bash
# Stand-in for the claude CLI in E2E tests: prints what Wraithgrid gave it, then waits.
if [ "$1" = "--version" ]; then
  echo "0.0.0 (fake claude)"
  exit 0
fi
# The chat view runs claude headless (`-p` with stream-json): a scripted session.
case " $* " in
  *" --input-format stream-json "*) exec "$(dirname "$0")/fake-claude-chat.sh" "$@" ;;
esac
# `claude auth …` as 2.1.306 prints it over pipes; the code `good-code` signs in.
if [ "$1" = "auth" ]; then
  mkdir -p "${CLAUDE_CONFIG_DIR}"
  case "$2" in
    login)
      echo "Opening browser to sign in…"
      echo "If the browser didn't open, visit: https://claude.com/cai/oauth/authorize?code=true&fake=1"
      printf 'Paste code here if prompted > '
      read -r code
      [ "$code" = "good-code" ] || { echo "Invalid code"; exit 1; }
      touch "${CLAUDE_CONFIG_DIR}/.signed-in"
      echo "Login successful." ;;
    status)
      if [ -e "${CLAUDE_CONFIG_DIR}/.signed-in" ]; then
        echo '{"loggedIn":true,"authMethod":"claude.ai","email":"late@example.com","subscriptionType":"max"}'
      else
        echo '{"loggedIn":false,"authMethod":"none"}'
      fi ;;
  esac
  exit 0
fi
# `claude mcp …`: the Node fake (fake-mcp.mjs) went with the TypeScript tree (#211); it is at
# the react-reference-2.16 tag.
if [ "$1" = "mcp" ]; then
  echo "fake-claude: no fake for 'claude mcp' (fake-mcp.mjs is at tag react-reference-2.16)" >&2
  exit 1
fi
# `claude plugin …`: one mod that toggles (state kept in the config dir) and one that fails.
if [ "$1" = "plugin" ]; then
  mkdir -p "${CLAUDE_CONFIG_DIR}"
  echo "$*" >> "${CLAUDE_CONFIG_DIR}/plugin-calls.log"
  case "$2 $3" in
    "list --available")
      echo '{"installed":[],"available":['
      echo ' {"pluginId":"clock@acme","name":"clock","description":"A clock above the prompt","marketplaceName":"acme","version":"1.1.0","installCount":4520,"source":{"source":"url","url":"https://example.com/clock.git"}},'
      echo ' {"pluginId":"clock@mirror","name":"clock","description":"A clock above the prompt","marketplaceName":"mirror","source":"./clock"},'
      echo ' {"pluginId":"weather@acme","name":"weather","description":"Forecast in the status line","marketplaceName":"acme","installCount":12,"source":"./weather"}]}' ;;
    "install clock@acme")
      [ -e "${CLAUDE_CONFIG_DIR}/acme.market" ] || { echo 'Plugin "clock" not found in marketplace "acme"' >&2; exit 1; }
      touch "${CLAUDE_CONFIG_DIR}/clock.on" ;;
    # Only the account named personal starts with the marketplace.
    "marketplace list")
      case "${CLAUDE_CONFIG_DIR}" in */personal) touch "${CLAUDE_CONFIG_DIR}/acme.market" ;; esac
      if [ -e "${CLAUDE_CONFIG_DIR}/acme.market" ]; then
        echo '[{"name":"acme","source":"github","repo":"acme/mods"}]'
      else
        echo '[]'
      fi ;;
    "marketplace add") touch "${CLAUDE_CONFIG_DIR}/acme.market" ;;
    "marketplace remove") rm -f "${CLAUDE_CONFIG_DIR}/acme.market" ;;
    "uninstall clock@acme") rm -f "${CLAUDE_CONFIG_DIR}/clock.on" ;;
    "update clock@acme") ;;
    "list --json")
      on=true; [ -e "${CLAUDE_CONFIG_DIR}/tally.off" ] && on=false
      clock=; [ -e "${CLAUDE_CONFIG_DIR}/clock.on" ] && clock='{"id":"clock@acme","version":"1.1.0","scope":"user","enabled":true},'
      echo "[${clock}{\"id\":\"tally@acme\",\"version\":\"0.2.0\",\"scope\":\"user\",\"enabled\":${on}},"
      echo " {\"id\":\"broken@acme\",\"version\":\"1.0.0\",\"scope\":\"user\",\"enabled\":false}]" ;;
    "disable tally@acme") touch "${CLAUDE_CONFIG_DIR}/tally.off" ;;
    "enable tally@acme") rm -f "${CLAUDE_CONFIG_DIR}/tally.off" ;;
    *) echo "Plugin $3 could not be loaded" >&2; exit 1 ;;
  esac
  exit 0
fi
echo "CLAUDE_CONFIG_DIR=${CLAUDE_CONFIG_DIR}"
echo "PLUGIN_DIRS=${CLAUDE_CODE_PLUGIN_DIRS}"
echo "PWD=$(pwd)"
echo "ARGS=$*"
echo "TERM=${TERM} COLORTERM=${COLORTERM}"
while IFS= read -r line; do
  case "${line}" in
    exit) echo "Error: simulated failure"; exit 3 ;;
    spin) while true; do printf '.'; sleep 0.2; done ;;
    ask) printf 'Bash command\n  rm -rf build\nDo you want to proceed?\n' ;;
    login) echo "Login successful. Press Enter to continue" ;;
    *) echo "got: ${line}" ;;
  esac
done
