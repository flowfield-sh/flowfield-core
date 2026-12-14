# Flowfield

Flowfield is a framework for building software factories with the coding agent you already use.

Give your agent a job that takes more than one session. It can run commands in parallel, delegate parts to other agents and pause for a decision. Flowfield keeps the source, logs, files and decisions together under one run ID.

Keep working in your usual chat. Open the dashboard when you want to inspect a result or answer a question. The next agent can pick up the same run. Save a **recipe** when you want to use the same steps again.

## Get started

[Install Flowfield](docs/installation.mdx) where your agent works. To build 0.14.0 from this branch on macOS or Linux, run

```sh
cargo install --git https://github.com/flowfield-sh/flowfield-core.git --branch experiment/rust-factory --locked flowfield
flowfield
```

Open the printed URL for the local dashboard. In your project, ask your agent to read `flowfield skill` and tell it what you want back, where the work can run and when to stop for review.

Work can run on your machine, in Docker or on a [shared controller](docs/workspaces.mdx). You choose the agents, models and tools.

**Coming from 0.13.0?** The Rust application uses a separate store. [Keep your existing workspace](docs/installation.mdx#already-have-a-flowfield-command) when you switch.

[Getting started](docs/getting-started.mdx) · [Dashboard](docs/metrics.mdx) · [Define your own steps](docs/extensions.mdx)

## Explore

- [How Flowfield works](docs/concepts.mdx) · [Choose a workflow](docs/introduction.mdx) · [Primitive reference](docs/primitives.mdx)
- [Configure an agent](docs/agents/overview.mdx) · [Connect steps](docs/tasks.mdx) · [Save recipes](docs/recipes.mdx) · [GitHub and other inputs](docs/integrations.mdx)
- [Environments](docs/execution.mdx) · [Trigger a recipe](docs/automation.mdx) · [Check multiple revisions](docs/matrix.mdx) · [Transfer files](docs/transfer.mdx)
- [Review files](docs/review.mdx) · [Share a controller](docs/workspaces.mdx)
- [Guide](docs/) · [CLI](docs/cli.mdx) · [MCP](docs/mcp-integration.mdx) · [Agent skill](factory/skills/flowfield/SKILL.md)
- [Build and test](factory/README.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [License](LICENSE)
