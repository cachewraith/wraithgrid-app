<div align="center">

<img src="build/banner.svg" alt="Beekumi: all your coding agents, side by side" width="100%" />

<br />
<br />

[Download](https://github.com/cachewraith/wraithgrid/releases/latest) &nbsp;·&nbsp;
[Guide](docs/GUIDE.md) &nbsp;·&nbsp;
[Themes](docs/THEMES.md) &nbsp;·&nbsp;
[Build from source](docs/BUILDING.md) &nbsp;·&nbsp;
[Changelog](docs/WHATS-NEW.md)

</div>

Beekumi is a desktop app for running several coding agents at once. Every chat or terminal has its
own account and its own project folder, and all of them work at the same time in one window.

It runs the official command-line tools as they are. It never reads, copies or proxies what is in
their account folders.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/chat-light.png" />
  <img src="docs/screenshots/chat-dark.png" alt="Beekumi with a project list on the left and two agent chats side by side, each under its own account" />
</picture>

## What it does

- **Several accounts at once.** Personal, work and client accounts side by side, each with its own
  sign-in, settings and history. No more signing out to switch.
- **Chat or terminal.** Read answers, diffs and approvals in a chat, or use the tool's own screen.
- **Git built in.** Changes, commits, pull requests and review comments beside the chat. An agent can
  work on its own branch in its own worktree, so two never edit the same files.
- **Usage in view.** Each account's limits and reset times. When one runs out, carry the same
  conversation on under another account.
- **Agents that keep running.** Close the window and they finish their work; open it and everything
  is where it was.
- **Teams.** Give a goal to a coordinator, which shares the work out between agents. You approve each
  merge.
- **Yours to extend.** Sandboxed plugins, themes, MCP servers, scheduled jobs and a command line.

The [guide](docs/GUIDE.md) covers all of it.

## Supported agents

| Agent | Command | Separate sign-in per account |
| --- | --- | --- |
| Claude Code | `claude` | Yes |
| Gemini CLI | `gemini` | Yes |
| Qwen Code | `qwen` | Yes |
| Codex | `codex` | Yes, unless Codex keeps it in the system keyring |
| Cursor Agent | `cursor-agent` | Yes, unless Cursor keeps it in the system keyring |
| Copilot CLI | `copilot` | Yes, unless Copilot keeps it in the system keyring |
| Antigravity CLI | `agy` | No, one sign-in per computer |
| opencode | `opencode` | No, one sign-in per computer |

Install the ones you use; Beekumi finds them on your `PATH`.

## Install

On Linux and macOS, this picks the right package and checks it against the release's checksums:

```sh
curl -fsSL https://raw.githubusercontent.com/cachewraith/wraithgrid/main/scripts/install.sh | sh
```

Or take a file from the [latest release](https://github.com/cachewraith/wraithgrid/releases/latest):

| System | File |
| --- | --- |
| Windows 10 (1809) or newer | `Setup …-x64.exe` |
| macOS 12 or newer | `…-mac-arm64.dmg` (Apple Silicon), `…-mac-x64.dmg` (Intel) |
| Ubuntu 22.04+, Debian 12+ | `…-amd64.deb` |
| Fedora | `…-x86_64.rpm` |
| Arch | `…-x64.pacman` |
| Other Linux | `…-x86_64.AppImage` |

The macOS app is not notarized yet: the first time, right-click it and choose **Open**. More on each
system is in the [platform notes](docs/GUIDE.md#platform-notes).

> [!NOTE]
> Beekumi was called Wraithgrid until version 2.19. An installed Wraithgrid updates itself to Beekumi
> and keeps your projects, chats, accounts and settings.

## Privacy

- Prompts, code and terminal output go only where the agent you run sends them.
- You sign in with a Beekumi account. The app sends it usage counts (hours open, features used),
  never prompts, code or file paths, and you can turn that off.
- Background agents listen on a local socket only you can open. There is no network port.

Details are in the [guide](docs/GUIDE.md#privacy-and-security).

## Contributing

Beekumi is written in Rust on [GPUI](https://www.gpui.rs). [Building](docs/BUILDING.md) explains how to
run it from source, and [Architecture](docs/ARCHITECTURE.md) how it fits together. Bug reports and pull
requests are welcome.

## License

[MIT](LICENSE) © cachewraith
