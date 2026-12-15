#!/usr/bin/env bash
# Stand-in for codex's sign-in in E2E tests (`codex login --device-auth`, `codex login status`
# as 0.163.0 prints them over pipes): the device page and one-time code, then signed in after
# WG_FAKE_CODEX_WAIT seconds (default 4). State is a file in CODEX_HOME; nothing else is run.
if [ "$1" = "--version" ]; then
  echo "codex-cli 0.0.0 (fake)"
  exit 0
fi
if [ "$1" = "login" ]; then
  mkdir -p "${CODEX_HOME:?}"
  case "$2" in
    --device-auth)
      echo "Welcome to Codex"
      echo "1. Open this link in your browser and sign in to your account"
      echo "   https://auth.openai.com/codex/device"
      echo ""
      printf '2. Enter this one-time code \033[90m(expires in 15 minutes)\033[0m\n'
      echo "   FAKE-C0DE1"
      sleep "${WG_FAKE_CODEX_WAIT:-4}"
      touch "${CODEX_HOME}/.signed-in"
      echo "Successfully logged in" ;;
    status)
      if [ -e "${CODEX_HOME}/.signed-in" ]; then
        echo "Logged in using ChatGPT" >&2
      else
        echo "Not logged in" >&2
      fi ;;
  esac
  exit 0
fi
echo "fake-codex: only 'login' is faked" >&2
exit 1
