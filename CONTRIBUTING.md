# Contributing

Bug reports, feature requests and feedback are welcome in [GitHub Issues](https://github.com/flowfield-sh/flowfield-core/issues).

We are not accepting external pull requests or code contributions at this time. Please open an issue instead.

For bugs, include the Flowfield version, operating system, steps to reproduce, and expected and actual behavior. Remove secrets and private project content from logs or screenshots.

Report security vulnerabilities [privately](SECURITY.md).

## Development checks

Use the Rust crate in [factory](factory/README.md), the React dashboard in [web/panel](web/panel/) and the [documentation](docs/).

Install stable Rust with rustfmt and Clippy, Node.js 24, pnpm 11.19.0, Git, tar and Python 3. Run `make setup` once. After changing the dashboard, run `pnpm --dir web build:panel` to update the embedded script.

- `make check` runs the Rust, installation, service, dashboard, adapter and documentation checks.
- `make smoke` exercises the dashboard in Chromium.
- `make release-check` runs both. CI also tests Docker isolation and builds all four native distributions.

## Compatibility checks

Treat [version 1 fixtures](factory/tests/fixtures/v1) and their expected hashes as published inputs. Keep the decoder and execution defaults for each supported format. Test upgrades from the oldest supported version, including paused reviews, registered recipes and repeat runs. Add new fixtures for changed formats. Update both JSON schemas and the bundled skill with any definition changes.

Append store transitions in [the upgrade module](factory/src/db/upgrade.rs). Test rollback and backup integrity, and reopen an earlier release’s store with the new build. Document any breaking CLI, MCP or service changes in the changelog.

## Release builds

A successful Tests run includes a standalone artifact with an installer, a versioned checksum manifest and four binaries. Inspect it before tagging. A matching `v0.14.x` tag runs the same checks and creates a draft GitHub release from that run's artifacts. Check the release notes, version, download links and fresh install before publishing. See [Installation](docs/installation.mdx) for the offline installer and upgrade process.
