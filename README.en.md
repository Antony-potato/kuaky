<p align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/capturas/portada-en-oscuro.webp">
  <img src="./docs/capturas/portada-en-claro.webp" width="100%" alt="kuaky. Your agents work. If they need you, quack.">
</picture>
</p>

<p align="center">
  <a href="https://github.com/Antony-potato/kuaky/releases/latest"><strong>Download</strong></a> &nbsp;&nbsp;
  <a href="#install">Install</a> &nbsp;&nbsp;
  <a href="./CONTRIBUTING.md#contributing-english">Contribute</a> &nbsp;&nbsp;
  <a href="./README.md">Español</a>
</p>

kuaky is a desktop app for working with your coding agents. It keeps the conversations, the project and git in one window, and lets you know when an agent needs you.

It works with Claude Code, Codex, Gemini CLI, OpenCode and Antigravity. It uses the ones already on your computer, with your own plan: it doesn't sell tokens or ask for API keys. It's built in Rust with [GPUI](https://github.com/zed-industries/zed) and [GPUI Kit](https://gpui-kit.com/), so it opens fast and stays light.

## What you can do

The project, the answers and the numbers in the screenshots are made up.

### Talk to each agent

You see what it read, what it changed and what it wants to run. You allow it with a button, and every edit comes with its diff so you decide what stays.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/capturas/chat-oscuro.webp">
  <img src="./docs/capturas/chat-claro.webp" width="100%" alt="A chat with Claude Code, which changed two files and asks for permission to run the tests. On the left, two more sessions: one working and one finished.">
</picture>

### Know how much you've used

Home adds up the tokens of all your agents and projects, and works out what they would have cost through the API. You also see how much of your plan's limit is left.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/capturas/usage-oscuro.webp">
  <img src="./docs/capturas/usage-claro.webp" width="100%" alt="kuaky's home with the tokens, sessions, time and equivalent cost of the last 30 days.">
</picture>

### See where you left off

The map groups sessions by goal: what's done, what's next and who is waiting for you. From there you can hand the work to another agent to review it, test it or carry on.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/capturas/map-oscuro.webp">
  <img src="./docs/capturas/map-claro.webp" width="100%" alt="The project map: five goals drawn as metro lines, with their steps and the agent working on each one.">
</picture>

### Review and merge pull requests

Read the pull request next to the conversation, open its files and merge it without leaving kuaky. Each session can work in its own copy of the project (a git worktree), so they don't get in each other's way. Pull requests use the [GitHub CLI](https://cli.github.com/).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/capturas/pr-oscuro.webp">
  <img src="./docs/capturas/pr-claro.webp" width="100%" alt="A pull request ready to merge, with the diff of one of its files, next to the chat that opened it.">
</picture>

### Compare models on the same task

Pick two or more. Each one solves it in its own copy, and you merge the one you like best. Since version 0.2.8.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./docs/capturas/compare-oscuro.webp">
  <img src="./docs/capturas/compare-claro.webp" width="100%" alt="The same task solved by Opus 5.6, Sonnet 5.6 and Codex, in three columns with their answer, their time and the lines they changed.">
</picture>

### And also

- **Agents that help each other.** One can open a session in another and hand over part of the work.
- **An editor when you need it.** Files, project search, terminals and language servers for errors, completion and go to definition.
- **Diagrams and preview.** An agent can draw you a diagram to explain something, or show your app running in a tab.

## Install

| Your computer | Download from the [latest release](https://github.com/Antony-potato/kuaky/releases/latest) |
| --- | --- |
| Mac with Apple Silicon | `kuaky-X.Y.Z-macos-arm64.zip` |
| 64-bit Windows | `kuaky-X.Y.Z-windows-x64-setup.exe` |

> [!NOTE]
> The installers aren't signed yet, so your system will ask you about them.
> - **Mac:** move `kuaky.app` to Applications and run `xattr -dr com.apple.quarantine /Applications/kuaky.app` once.
> - **Windows:** if you see "Windows protected your PC", click **More info → Run anyway**. You don't need to be an administrator.

To start:

1. **Pick an agent.** kuaky finds the ones you're already signed in to. If one is missing, install it in **Settings → Agents**.
2. **Open a folder** with your project.
3. **Write the first message.**

When a new version comes out, an **Update** button shows up in the title bar.

### Build from source

```bash
cargo run                  # opens kuaky
cargo test --workspace     # runs the tests
script/bundle-macos.sh     # macOS: creates target/release/bundle/kuaky.app
```

## Contribute

Small, focused fixes are the easiest to merge. For a big change, open an issue first so we can agree on it.

- Read [CONTRIBUTING.md](./CONTRIBUTING.md#contributing-english) before opening a pull request. You sign the [CLA](./CLA.md) once, on your first PR.
- Found a security problem? Don't open an issue: see [SECURITY.md](./SECURITY.md).
- The [design notes](./docs/) (in Spanish) explain the stack and the plan.
- Take the screenshots again with `script/capturas/capturar.sh`.

## License

kuaky is free software: you can use it, change it and share it under the [GNU General Public License v3.0 or later](./LICENSE). Code taken from other projects is listed in [THIRD_PARTY.md](./THIRD_PARTY.md).

## Name and forks

The GPL covers **the code only**. It gives no rights over the **kuaky** name, its logo or its icon.

If you fork or redistribute kuaky:

- **Use your own name and icon** in any public fork, build, website or app store.
- **Make it clear that your project isn't official**, and that kuaky doesn't endorse it and isn't affiliated with it.

© 2026 Antonio Cortazar Jimenez
