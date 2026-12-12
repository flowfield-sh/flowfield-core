# Flowfield

Flowfield is a modular software factory for coding agents. It runs commands and agents on copies of your code and saves the files and test results together.

If a reviewer asks for another test tomorrow, your agent can run it against the exact files you reviewed today. The branch can move and the chat can end without losing that work.

Any agent with shell access can use Flowfield. It can run a single check, connect several steps or delegate work to Codex, Claude Code or Pi.

## Get started

On macOS and Linux, [binary releases](https://github.com/flowfield-sh/flowfield-core/releases/latest) include an installer that works without Rust. If the release lists only Python packages, [build from source](docs/installation.mdx#build-from-source).

```sh
curl -fsSL https://github.com/flowfield-sh/flowfield-core/releases/latest/download/install.sh | sh
flowfield --version
```

The installer uses `~/.local/bin`. If you already have a `flowfield` command, see [installation and updates](docs/installation.mdx).

## Try one check

Use the system’s `expr` program to subtract a refund in cents. This needs no project, Docker or model account.

```sh
flowfield run --allow-local --expect 900 -- expr 1200 - 300
```

Look for **passed**. Open the printed HTML report and expand **run** to see `900`. Change `-` to `+` and run the check again. The program still exits successfully, but Flowfield catches the wrong total.

`--allow-local` runs trusted commands with your account’s permissions. For checks that should stay off your desktop, see [running in Docker](docs/getting-started.mdx) or [using a shared machine](docs/workspaces.mdx).

## Try it with your agent

Give your agent the [Flowfield skill](factory/skills/flowfield/SKILL.md) or run `flowfield skill` to print it. Then try a request like this in a project of your own.

> Reproduce the bug on a copy of this revision. If you can confirm it, propose a fix and test the same files against a second case. Show me both results before changing my checkout.

## Documentation

- [Human guide](docs/) · [Getting started](docs/getting-started.mdx) · [Building blocks](docs/concepts.mdx)
- [Worker context](docs/agents/overview.mdx) · [Connect steps](docs/tasks.mdx) · [Review and keep files](docs/review.mdx) · [Track time and usage](docs/metrics.mdx)
- [CLI reference](docs/cli.mdx) · [Read one run over MCP](docs/mcp-integration.mdx) · [Troubleshooting](docs/troubleshooting.mdx)
- [Examples](factory/examples/) · [Build from source](factory/README.md) · [Feedback](CONTRIBUTING.md) · [Security](SECURITY.md) · [License](LICENSE)
