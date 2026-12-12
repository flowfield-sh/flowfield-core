# Flowfield

**A modular software factory for the coding agent you already use.**

Your agent fixes a refund bug. The first test passes. Then you think of a customer who got two refunds. Can you check the exact file you just reviewed, even if the branch has moved?

Flowfield keeps the source, the proposed files and the results of each check together. Your agent can test the saved file again without asking a model to recreate it. You can inspect the evidence offline and decide what to keep.

Keep your chat, harness and model. The agent can call one command, connect several steps or skip Flowfield when a direct answer is enough.

## Try one check

This is the **Rust preview** for macOS and Linux. With Git and [Rust 1.90+](https://rustup.rs/) installed, run these commands in a terminal. The example uses the system’s `expr` program to subtract a refund in cents. It needs no repository, Docker or model account.

```sh
cargo install --git https://github.com/flowfield-sh/flowfield-core.git --branch experiment/rust-factory --locked flowfield-factory
flowfield-factory run --allow-local --expect 900 -- expr 1200 - 300
```

Look for **passed**. Open the printed HTML report and expand **run** to see `900`. Change `-` to `+` and run the check again. The program still exits successfully, but Flowfield catches the wrong total.

`--allow-local` runs trusted commands with your account’s permissions. For checks that should stay off your desktop, see [running in Docker](docs/getting-started.mdx) or [using a shared machine](docs/workspaces.mdx).

## Try it with your agent

Give your agent the [Flowfield skill](factory/skills/flowfield/SKILL.md) or run `flowfield-factory skill` to print it. Then try a request like this in a project of your own.

> Reproduce the bug on a copy of this revision. If you can confirm it, propose a fix and test the same files against a second case. Show me both results before changing my checkout.

## Find your next step

- [Human guide](docs/) · [Install over SSH](docs/installation.mdx) · [Building blocks](docs/concepts.mdx)
- [Connect steps](docs/tasks.mdx) · [Review and keep files](docs/review.mdx) · [Track time and usage](docs/metrics.mdx)
- [CLI reference](docs/cli.mdx) · [Read one run over MCP](docs/mcp-integration.mdx) · [Troubleshooting](docs/troubleshooting.mdx)
- [Examples](factory/examples/) · [Build from source](factory/README.md) · [Feedback](CONTRIBUTING.md) · [Security](SECURITY.md) · [License](LICENSE)

Using the published workspace app? Its [0.13 guide](https://docs.flowfield.sh/getting-started) covers that version. The preview has a separate executable and store.
