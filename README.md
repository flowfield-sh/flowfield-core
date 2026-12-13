# Flowfield

Flowfield is a modular software factory for coding agents. It helps the agent you already use turn a request into a tested change you can review.

Your agent assembles the workflow. It can run a single check on a copy of your code or split implementation, testing and review across several agents. You choose where the work runs and when it needs your approval.

When a reviewer asks for one more test, the agent can run it against the exact files you reviewed, even after the branch moves. A new session can pick up the result by ID.

## Get started

[Install Flowfield](docs/installation.mdx) on macOS or Linux. For 0.14.0 from source, run

```sh
cargo install --git https://github.com/flowfield-sh/flowfield-core.git --branch experiment/rust-factory --locked flowfield
```

Open one of your own projects in your usual coding agent and ask it to run your tests.

> Use Flowfield to run this project’s tests on a clean copy. Leave my edits alone. Tell me which tests ran, what failed and where I can see the report.

For a trusted project with a `make test` target, the agent can run

```sh
flowfield run --repo . --allow-local -- make test
```

The command runs with your host account’s permissions. For a container, use `--image IMAGE` instead of `--allow-local` with an installed test image. [Getting started](docs/getting-started.mdx) walks through the result.

## Explore

- [How Flowfield works](docs/concepts.mdx) · [Choose a workflow](docs/introduction.mdx) · [Primitive reference](docs/primitives.mdx)
- [Configure an agent](docs/agents/overview.mdx) · [Connect steps](docs/tasks.mdx) · [Save recipes](docs/recipes.mdx) · [GitHub and other inputs](docs/integrations.mdx)
- [Environments](docs/execution.mdx) · [Trigger a workflow](docs/automation.mdx) · [Check multiple revisions](docs/matrix.mdx) · [Transfer files](docs/transfer.mdx)
- [Review files](docs/review.mdx) · [Dashboard and usage](docs/metrics.mdx) · [Share a controller](docs/workspaces.mdx)
- [Guide](docs/) · [CLI](docs/cli.mdx) · [MCP](docs/mcp-integration.mdx) · [Agent skill](factory/skills/flowfield/SKILL.md)
- [Build and test](factory/README.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [License](LICENSE)
