# Flowfield Factory

Experimental Rust runtime for coding agents on macOS and Linux. The existing Flowfield app and its data stay separate. The CLI runs short commands directly or supervises a recipe of independent, bounded steps. No model call is required.

## Try it

Build from this directory with stable Rust 1.90 or later. A normal installation only needs the single executable, Git and tar for source snapshots, and any engines you select.

```sh
cargo install --path . --locked
docker pull alpine:3.22
flowfield-factory plan examples/compare.json
flowfield-factory apply examples/compare.json
```

The example computes a refund incorrectly and correctly in parallel, then checks both totals. Open the printed local HTML report and expand **verify**. Nothing is served or opened automatically. To try the CLI without Docker, explicitly authorize a trusted host command.

```sh
flowfield-factory run --allow-local -- printf 'first result\n'
flowfield-factory run --allow-local -- printf 'second result\n'
flowfield-factory list
flowfield-factory compare FIRST_ID SECOND_ID
```

Use `--json` for structured output. Run IDs point into `~/.flowfield-factory`. Set `--home DIR` or `FLOWFIELD_FACTORY_HOME` for a separate store. Keep the store private and on a local filesystem. Only use trusted recipes. Artifacts, commands and local logs can contain sensitive material. Never pass secrets as command arguments or include sensitive files in snapshots.

## Operations

* `run --repo PATH --at HEAD --image IMAGE --output FILE -- PROGRAM ARG...` exports the specified Git commit and runs the argv in a fresh copy. With no repository, the working directory starts empty. `--at working` copies tracked files present on disk. Review dirty inputs first. Pause edits while capturing. Git archive honors export attributes. Symlinks and submodules are unsupported.
* `plan FILE` validates the JSON schema, IDs, paths and dependency graph. `apply FILE` executes that graph. Each step has its own source copy. Declare dependencies with `needs`. Read immutable copies of predecessor files from `.inputs/STEP/artifacts/FILE`, or `.inputs/STEP/stdout` and `stderr`. Failure skips dependent work. Independent checks continue. Set `parallel` from 1 to 16 and a step's `resource` string for exclusive use among cooperating processes on this store.
* `run` and `apply` support `--detach` when your host allows background processes. Use `wait ID --seconds 30`, `show ID`, `logs ID STEP stderr`, `report ID` and `stop ID`. Detached launch confirms submission only. A step defaults to 300 seconds and checks combined log size against 32 MiB. A requested stop is asynchronous. Wait for the terminal state.
* `repeat ID` starts a new run on the stored snapshot. `compare A B --step ID --file artifacts/FILE` compares the selected content and shows the first differing line on smaller files. Equality does not imply either command passed. `logs ID STEP artifacts/FILE` reads verified evidence. Use the exact files for binary outputs.
* Exit code 0 indicates successful execution or inspection. Exit 1 means an unsuccessful run or expired wait. Exit 2 means the request could not be processed.

## Execution boundary

With `image`, the CLI resolves an already installed Docker image to its immutable ID. It runs as the caller's numeric user, disables network and new privileges, drops capabilities, uses a read-only root, and mounts only the individual work copy. Use a local Docker engine. No automatic pulls, graphical desktop, Docker socket or fallback to host execution. Use separate infrastructure for hostile code.

Host commands require `--allow-local`. They receive an isolated working copy and scratch HOME and TMPDIR. They retain the operating system permissions of your account. They can access other files, use the network and launch windows. Only select them for trusted foreground programs. Keep child processes in the owned process group.

## Development

Run `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings` and `cargo test --locked`. Ordinary tests run offline after fetching dependencies and make no model calls. The [Flowfield skill](skills/flowfield/SKILL.md) documents the contract for a host agent.

## Native agents and questions

Run `flowfield-factory doctor` to find executables. Check sign-in and any quota before calling a native harness. Use `flowfield-factory skill` to print the included instructions. Place them in the selected host's skill directory as `flowfield/SKILL.md`. Keep existing skills intact.

```sh
flowfield-factory agent codex "Review total.py and explain how it treats refunds" --repo /path/to/fixture
```

Direct `agent` explicitly requests one native session. In a recipe declare `agent` with `harness` (codex, claude or pi), `prompt`, an optional `model` and optional `write`. Native agents run locally with their own authentication and permissions. They default to read-oriented tools. They can access more than the current directory. Use them only in trusted environments. For isolation, run the entire factory on a dedicated machine. A command's `image` applies only to that step.

Pass `--agents N` on apply or repeat to bound the number of declared native sessions. Default zero. This is separate from permitting host commands. It cannot police arbitrary work performed by a trusted program. Steps can include `expect` to require exact UTF-8 stdout with trailing line endings ignored. Missing or incorrect evidence fails the step regardless of exit status. A `question` pauses at a durable checkpoint and returns exit 3. `answer ID STEP TEXT` continues it and supplies TEXT to dependents as stdout. `--reject` fails that step. This is a workflow decision in a trusted store. It grants no Git privileges.

The [repair fixture](examples/repair.json) is an opt-in live exercise. It uses one Codex call and the installed Docker images python:3.13-alpine and alpine:3.22. Put [total.py](examples/total.py) at the root of an otherwise disposable Git repository and commit it there. Then use these commands from the factory directory.

```sh
flowfield-factory plan examples/repair.json
flowfield-factory apply examples/repair.json --repo /path/to/fixture --agents 1
flowfield-factory logs RUN_ID repair artifacts/total.py
flowfield-factory answer RUN_ID review 'Keep the verified fixture'
```

Each native step must report a completed answer. Captured token usage belongs to that step. Codex counts cached input inside input. Claude and Pi add disjoint cache components. Unknown counters and prices remain unknown. Harness-reported dollar values may be estimates. Outside conversations and nested model usage are outside the meter.
