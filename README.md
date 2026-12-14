<h1 align="center">Flowfield</h1>

<p align="center"><strong>Build your own software factory.</strong></p>
<p align="center">Give your coding agent a way to run work in parallel, pause for review<br>and pick up where another session left off.</p>

<p align="center">
  <a href="https://flowfield.sh">Website</a> · <a href="docs/getting-started.mdx">Get started</a> · <a href="docs/">Documentation</a>
</p>

<p align="center">
  <a href="https://github.com/flowfield-sh/flowfield-core/releases/latest"><img src="https://img.shields.io/github/v/release/flowfield-sh/flowfield-core?logo=github&amp;logoColor=white&amp;color=2563eb" alt="Latest release"></a>
  <a href="https://github.com/flowfield-sh/flowfield-core/actions/workflows/tests.yml"><img src="https://img.shields.io/github/actions/workflow/status/flowfield-sh/flowfield-core/tests.yml?branch=experiment%2Frust-factory&amp;label=tests" alt="Tests"></a>
  <a href="docs/"><img src="https://img.shields.io/badge/docs-guide-2563eb" alt="Documentation"></a>
</p>

Flowfield is a framework for building software factories with the coding agent you already use. You describe the work in your usual chat. Your agent can use Flowfield for just the parts that need isolation, coordination or a result that lasts beyond the conversation.

## How it works

- A **step** runs a command, delegates work to an agent or asks a person to decide. Connect steps by their inputs and outputs so independent work can run in parallel.
- An **environment** sets where and how a step runs. Use your machine, a Docker image or a shared controller with your existing tools.
- A **run** ties the steps to a **snapshot** of the source. Its **artifacts** are the files you and other agents can inspect or reuse, even after the branch moves.
- A **recipe** saves the steps for next time. Keep it in the project or share it in Git. A **workstream** groups related runs across sessions.

Open the dashboard to follow progress, inspect files and answer questions. Another agent can use the same project and run ID to continue the work.

## Get started

To build this branch on macOS or Linux, run

```sh
cargo install --git https://github.com/flowfield-sh/flowfield-core.git --branch experiment/rust-factory --locked flowfield
flowfield
```

Open the printed dashboard URL. Ask your agent to read `flowfield skill` and check which recipes are available for your project. You can also [connect an MCP client](docs/mcp-integration.mdx).

[Installation and updates](docs/installation.mdx) covers standalone releases and switching from 0.13.0. See the [primitive reference](docs/primitives.mdx) for the full set of building blocks.
