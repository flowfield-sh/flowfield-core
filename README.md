# Flowfield

A modular software factory your coding agent assembles when it needs one. Keep the conversation, model and tools you use today.

Ask your agent to reproduce a bug in Docker, save the failing output and check a candidate file. It can use just the parts it needs. If an explanation is enough, it can answer directly.

## Try the Rust preview

This branch contains the experimental [Rust runtime](factory/) for macOS and Linux. The [published Flowfield workspace app](https://github.com/flowfield-sh/flowfield-core/tree/main) remains separate. The preview has its own executable and data directory.

With Rust 1.90+, Git, GitHub SSH access and a local Docker engine, run a check without making a model call.

```sh
CARGO_NET_GIT_FETCH_WITH_CLI=true cargo install --git ssh://git@github.com/flowfield-sh/flowfield-core.git --branch experiment/rust-factory --locked flowfield-factory
docker pull alpine:3.22
flowfield-factory run --image alpine:3.22 --expect 900 -- expr 1200 - 300
```

Open the printed local report and expand **run**. The output should be `900`. Nothing opens automatically.

- [Guide for people](docs/) covers installation, the first check, building blocks, handoff and troubleshooting.
- [Skill for agents](factory/skills/flowfield/SKILL.md) explains how to choose operations and respect limits.
- [Examples](factory/examples/) include parallel checks and an optional Codex repair.
- [Independent verification](factory/docs/studio.md) shows how to check a saved candidate and hand off the reviewed files.

See the [implementation guide](factory/README.md) for build commands and the [license](LICENSE).
