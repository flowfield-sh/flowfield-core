<h1 align="center">Flowfield</h1>

<p align="center"><strong>Build your own software factory.</strong></p>
<p align="center">Your coding agent puts the steps together.<br>Flowfield runs them on your infrastructure and keeps the results.</p>

<p align="center">
  <a href="https://flowfield.sh">Website</a> · <a href="docs/getting-started.mdx">Get started</a> · <a href="docs/">Documentation</a>
</p>

<p align="center">
  <a href="https://github.com/flowfield-sh/flowfield-core/releases/latest"><img src="https://img.shields.io/github/v/release/flowfield-sh/flowfield-core?logo=github&amp;logoColor=white&amp;color=2563eb" alt="Latest release"></a>
  <a href="https://github.com/flowfield-sh/flowfield-core/actions/workflows/tests.yml"><img src="https://img.shields.io/github/actions/workflow/status/flowfield-sh/flowfield-core/tests.yml?branch=experiment%2Frust-factory&amp;label=tests" alt="Tests"></a>
  <a href="docs/"><img src="https://img.shields.io/badge/docs-guide-2563eb" alt="Documentation"></a>
</p>

[![Flowfield waiting for a decision after building and checking an archive in Docker](https://raw.githubusercontent.com/flowfield-sh/flowfield-core/experiment/rust-factory/docs/images/run-review.png)](https://raw.githubusercontent.com/flowfield-sh/flowfield-core/experiment/rust-factory/docs/images/run-review.png)

Flowfield is a framework for building software factories with the coding agent you already use. Your agent can run commands and other agents in parallel, pause for a decision and save a workflow for next time. A new session can pick up the same files and see what you approved.

## Get started

```sh
curl -fsSL https://github.com/flowfield-sh/flowfield-core/releases/latest/download/install.sh | sh
```

Run `flowfield` to open the dashboard in your browser. Use `flowfield --no-open` to print the URL instead. In a project you already work on, ask your agent to read `flowfield skill` and check for saved recipes. You can also [connect an MCP client](docs/mcp-integration.mdx).

The [installation guide](docs/installation.mdx) covers updates and [building from source](docs/installation.mdx#build-from-source).

## How it works

- A **step** runs a command, delegates work to an agent or asks a person to decide. Connect steps by their inputs and outputs so independent work can run in parallel.
- An **environment** sets where and how a step runs. Use your machine, a Docker image or a shared controller with your existing tools.
- A **run** ties the steps to a **snapshot** of the source. Its **artifacts** are the files you and other agents can inspect or reuse, even after the branch moves.
- A **recipe** saves the steps for next time. Save it in the library or [keep it in Git](docs/repository.mdx). A **workstream** groups related runs across sessions.

See the [glossary](docs/glossary.mdx) for definitions and examples.

## Screenshots

| [Runs](https://raw.githubusercontent.com/flowfield-sh/flowfield-core/experiment/rust-factory/docs/images/runs.png) | [Recipes](https://raw.githubusercontent.com/flowfield-sh/flowfield-core/experiment/rust-factory/docs/images/recipe.png) | [Reports](https://raw.githubusercontent.com/flowfield-sh/flowfield-core/experiment/rust-factory/docs/images/report.png) | [Image comparison](https://raw.githubusercontent.com/flowfield-sh/flowfield-core/experiment/rust-factory/docs/images/compare-images.png) |
| --- | --- | --- | --- |
| [![Recent runs and pending reviews](https://raw.githubusercontent.com/flowfield-sh/flowfield-core/experiment/rust-factory/docs/images/runs.png)](https://raw.githubusercontent.com/flowfield-sh/flowfield-core/experiment/rust-factory/docs/images/runs.png) | [![A saved recipe and its runs](https://raw.githubusercontent.com/flowfield-sh/flowfield-core/experiment/rust-factory/docs/images/recipe.png)](https://raw.githubusercontent.com/flowfield-sh/flowfield-core/experiment/rust-factory/docs/images/recipe.png) | [![Markdown report with measurements](https://raw.githubusercontent.com/flowfield-sh/flowfield-core/experiment/rust-factory/docs/images/report.png)](https://raw.githubusercontent.com/flowfield-sh/flowfield-core/experiment/rust-factory/docs/images/report.png) | [![Before and after screenshots](https://raw.githubusercontent.com/flowfield-sh/flowfield-core/experiment/rust-factory/docs/images/compare-images.png)](https://raw.githubusercontent.com/flowfield-sh/flowfield-core/experiment/rust-factory/docs/images/compare-images.png) |

---

[Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Apache 2.0](LICENSE)
