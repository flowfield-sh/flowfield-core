# Flowfield

Flowfield is a framework for building software factories with the coding agent you already use.

Your agent assembles the work from commands, other agents and human decisions. Each run keeps its source, steps and outputs together. You can close a chat, review the result later and give another agent the run ID.

Keep your existing tools and models. Run work on your machine, in Docker or on a shared controller. Save the procedures your team wants to repeat as recipes in a project or in Git.

## Get started

[Install Flowfield](docs/installation.mdx) on macOS or Linux. For a source build of 0.14.0, run

```sh
cargo install --git https://github.com/flowfield-sh/flowfield-core.git --branch experiment/rust-factory --locked flowfield
flowfield
```

Open the private dashboard link. In your usual coding agent, ask it to read `flowfield skill` and use Flowfield for the next task that benefits from background work, isolation or review.

[Getting started](docs/getting-started.mdx) · [Dashboard](docs/metrics.mdx) · [Define your own steps](docs/extensions.mdx)

## Explore

- [How Flowfield works](docs/concepts.mdx) · [Choose a workflow](docs/introduction.mdx) · [Primitive reference](docs/primitives.mdx)
- [Configure an agent](docs/agents/overview.mdx) · [Connect steps](docs/tasks.mdx) · [Save recipes](docs/recipes.mdx) · [GitHub and other inputs](docs/integrations.mdx)
- [Environments](docs/execution.mdx) · [Trigger a workflow](docs/automation.mdx) · [Check multiple revisions](docs/matrix.mdx) · [Transfer files](docs/transfer.mdx)
- [Review files](docs/review.mdx) · [Share a controller](docs/workspaces.mdx)
- [Guide](docs/) · [CLI](docs/cli.mdx) · [MCP](docs/mcp-integration.mdx) · [Agent skill](factory/skills/flowfield/SKILL.md)
- [Build and test](factory/README.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [License](LICENSE)
