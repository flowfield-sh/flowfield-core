# Changelog

## 0.14.0

Flowfield is now a Rust framework for building software factories with your coding agent. Start in your usual chat, define steps in a recipe and inspect results in a local dashboard.

- Run commands locally or in Docker, start Codex, Claude Code or Pi workers, and share registered recipes over SSH.
- Keep source snapshots, files, logs and decisions across sessions. Reviewers can see when the checkout has moved since a run began.
- Run `flowfield` to open the dashboard in a terminal session or `flowfield --no-open` to print the URL.
- Track usage, API cost estimates, queue position and review time across projects.
- Set up a checkout with `flowfield init`. Check recipes before committing them with `flowfield validate`.
- Inspect storage by run and project. Keep history by default and review what cleanup would remove.
- Check for updates with `flowfield update --check`. Close running services and clients before replacing a managed install.

### Compatibility

This release establishes version 1 of the recipe and settings formats, including step definitions. Future releases will provide an upgrade path for published Rust stores and supported definitions. CLI, MCP and service interfaces can change during 0.x. Breaking changes will be listed here.

### Switching from 0.13.0

Existing workspaces stay with 0.13.0. Choose a new home for 0.14.0 and check which executable is on your path. See [installation and updates](docs/installation.mdx).

[Earlier releases](https://github.com/flowfield-sh/flowfield-core/releases)
