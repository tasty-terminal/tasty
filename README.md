# Tasty

<img src="assets/icons/tasty-icon.svg" alt="Tasty logo" width="96" height="96" />

한국어: [README.ko.md](README.ko.md)

> **Tasty** is a cross-platform, GPU-accelerated terminal emulator designed for AI coding agents. It coordinates multiple agents, runs without a GUI, and lets agents use IPC/CLI commands with explicit target IDs across Windows, macOS, and Linux. (Detailed docs are in Korean — start at [`docs/index.md`](docs/index.md).)

[![Version](https://img.shields.io/badge/version-0.18.0-blue)](CHANGELOG.md)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](#license)
[![Platforms](https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux-lightgrey)](docs/installation.md)
[![Workspace](https://img.shields.io/badge/workspace-72%20crates-orange)](crates/)

People can work with the keyboard and mouse while agents perform their own tasks through IPC/CLI. Agent commands do not depend on which terminal the user has focused.

## Separation of User Actions and Agent Actions

Every Tasty API strictly separates **user actions** (keyboard/mouse/native OS input) from **agent actions** (IPC methods/CLI subcommands). Side effects of agent actions never touch the user's focus, history, or selection state — features that *replay* user input (key injection, forced focus switches, etc.) do not exist on the release IPC/CLI surface (debug-only isolation). Full principles: [user control and data](docs/principles/control-and-data.md) and the [focus policy](docs/design/policies/focus.md).

## Core Values

- **Cross-platform** — Windows / macOS / Linux, all native (winit + wgpu).
- **GPU-accelerated rendering** — cell-based shaders, stable prepare/draw even with 10+ surfaces.
- **Hexagonal architecture** — model + ports + adapters + view + host_api separation, 66-crate workspace.
- **Agent control** — IPC/CLI commands use target IDs and preserve the user’s focus. Input simulation is available only in debug builds.

## Main Systems

Three systems are built on top of the terminal. All three work from both the GUI and the CLI.

### Agent orchestration with a workflow

Agents hand work to other agents, and Tasty runs it in order.

- Tasks form a dependency graph driven by a state machine. A task starts once everything it depends on has finished, and a dependency cycle is rejected when the task is created.
- When a task fails, its downstream tasks can be skipped, allowed to continue, or replaced by a fallback task.
- A finished task's output can be passed into a later task as input. A reduce task merges several results into one: first success, all, JSON merge, text concatenation, or a custom command.
- Resource pools hand out one of several like resources (working folders, ports, devices) to each request and take it back when the request ends, barriers wait until several agents have arrived, and rate limits throttle calls.
- A Claude or Codex child can be a node in the graph. The default completion states are idle or needs_input for Claude, and idle for Codex. Codex approval waits do not complete the node. A child exit invokes the failure policy.
- Progress shows as a live graph in a tab (`tasty new tab --type workflow_graph`) and as JSON or Graphviz dot from the CLI.

Details: [`docs/features/agent-collaboration/index.md`](docs/features/agent-collaboration/index.md)

### Plugins in their own processes

- Every plugin runs as a separate OS process and talks to the host over local TCP with JSON messages. The host checks that each plugin still responds, and one that stops responding is listed under "needs attention" in the plugin window.
- Plugins are set up to exit when the host exits, using a Job Object on Windows, a parent-death signal on Linux, and an SDK watchdog on macOS.
- A plugin can add CLI subcommands, IPC namespaces, its own surface types (rendered by the plugin itself or shown in a web view), popups and tool menu entries, file handlers, settings pages, hook events, and completion rules for workflow tasks.
- The manifest is the plugin's contract with the host. It declares what the plugin adds and which events it subscribes to and publishes, and the host checks it for conflicts and duplicates at install and load time. Manifests are signed with ed25519, and a plugin with an unknown key or without verification asks for confirmation before it is installed.
- The Markdown, Image, HTML, Git, and Clipboard viewers and the Claude Code, Codex, Pi, Oh My Pi (OMP), and OpenCode integrations that ship with Tasty are plugins built on the same SDK as third-party ones.

Details: [`docs/features/plugin-system/index.md`](docs/features/plugin-system/index.md), [`docs/dev-guide/plugin-development.md`](docs/dev-guide/plugin-development.md)

### Remote attach

- Connect to a Tasty instance already running on another machine and keep working in its workspaces from your own window. A single surface or a whole workspace can be attached. It appears locally as a mirror, and your input goes to the remote PTY.
- One client holds an attached surface at a time. A second attach is refused and told who the holder is, and input from the remote machine's own keyboard and agents is blocked while the hold lasts.
- The hold is released when the connection closes or when heartbeats stop (sent every 5 seconds, declared dead after 30 by default, configurable). The user at the remote machine can force a detach at any time.
- Tasty adds no encryption of its own and opens no port to the network for attach. The IPC server that accepts attach connections listens on loopback only, and the client reaches it through a tunnel opened with the system `ssh`. Each attach connection is then checked with a connection token and a device signature.
- A local workspace can be mapped to a remote profile and workspace, and then it attaches automatically when it is activated.

Details: [`docs/features/remote-attach/index.md`](docs/features/remote-attach/index.md), [`docs/features/remote-profiles/index.md`](docs/features/remote-profiles/index.md)

## Installation

Full instructions: [`docs/installation.md`](docs/installation.md).

Grab prebuilt binaries for macOS (DMG), Windows (MSI), and Linux (AppImage, etc.) from **[GitHub Releases](https://github.com/tasty-terminal/tasty/releases/latest)**. The source tree can be ahead of the latest release, so build from source below if you need the newest features.

```bash
# Build from source (all platforms)
git clone https://github.com/tasty-terminal/tasty.git
cd tasty
cargo build --release
./target/release/tasty
```

## Key Features

- **Orchestrate multiple AI agents in one terminal** — a workflow plus barrier / resource pool / reduce / rate-limit collaboration primitives coordinate parallel work ([`docs/features/agent-collaboration/index.md`](docs/features/agent-collaboration/index.md))
- **Runs fully headless** — create, tear down, and drive surface I/O with CLI/IPC alone, so it drops straight into CI/server environments (headless build: `cargo build --no-default-features`; the flag `--headless` does not make a GUI build headless, [`docs/features/headless-pty/index.md`](docs/features/headless-pty/index.md))
- **Select and copy with the keyboard alone** — vi-style copy mode (hjkl movement, visual selection, search) with GPU cursor visualization ([`docs/features/clipboard/index.md`](docs/features/clipboard/index.md))
- **Produce installers in one step** — `cargo build --profile dist` plus a Justfile wrapper auto-builds DMG / MSI / AppImage
- **Extend it yourself with plugins** — an SDK with a manifest schema and signature-based trust ([`docs/features/plugin-system/index.md`](docs/features/plugin-system/index.md))
- **Share context between agents** — Blackboard / Plan / Cache let multiple agents exchange the same working context ([`docs/design/systems/memory.md`](docs/design/systems/memory.md))
- **Pinpoint output per shell command** — recognizes shell prompt boundaries to capture exactly "this command's output" ([`docs/features/terminal-output/index.md`](docs/features/terminal-output/index.md))
- **Watch terminal output live and trigger follow-up work** — parses PTY output lines and writes the results to memory or files ([`docs/features/terminal-output/index.md`](docs/features/terminal-output/index.md))
- **Cap agent token spend automatically** — tracks and aggregates usage, auto-blocking once a cost cap is exceeded ([`docs/features/telemetry/index.md`](docs/features/telemetry/index.md))
- **Theme it your way** — a user-customizable theme system built on a 4px grid and a 14px font-size ceiling ([`docs/features/themes/index.md`](docs/features/themes/index.md))
- **Run several child Claude instances and get notified as each finishes** — spawn/tell return immediately, and a completion notification arrives automatically whenever a child goes idle, needs input, or exits ([Claude plugin documentation](https://github.com/tasty-terminal/tasty-official-plugins/blob/develop/docs/plugins/claude/index.md))

## Documentation

- Index: [`docs/index.md`](docs/index.md)
- User guide (for people who install Tasty): [Tasty guide](https://tasty.zilhak.org/guide/) — from installing to layout and settings
- Getting started for agents: [Driving the terminal with the tasty CLI](https://tasty.zilhak.org/guide/agents/cli/) — a first walkthrough that creates a working terminal, sends a command and reads its output. Other commands are in the [CLI command reference](https://tasty.zilhak.org/guide/agents/cli-reference/)
- Feature specifications: [`docs/installation.md`](docs/installation.md), [`docs/features/`](docs/features/index.md)
- API and schema reference: [`docs/reference/`](docs/reference/index.md) (api / event-catalog / output-parsers / environments / plan.schema.json)
- Developer guides: [`docs/dev-guide/`](docs/dev-guide/)
- Stability policy: the "Stability Policy" section of [`docs/dev-guide/api-conventions.md`](docs/dev-guide/api-conventions.md)

## Architecture

A hexagonal architecture (model + ports + adapters + view + host_api separation) across a 66-crate workspace. Full structure: [`docs/architecture/`](docs/architecture/).

## License

MIT — [`LICENSE`](LICENSE). Bundled third-party assets and their notices: [`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md).
