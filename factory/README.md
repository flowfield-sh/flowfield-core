# Flowfield Factory

Experimental Rust runtime for coding agents on macOS and Linux. The existing Flowfield app and its data stay separate. The CLI runs short commands directly or supervises a recipe of independent, bounded steps. No model call is required.

## Rust preview 0.3.5

Start with the [guide for people](../docs/). Your existing agent can call one command or assemble a recipe. It keeps its conversation and model. Native workers are optional.

Use `inputs` to send a check only the files it needs. If a later step fails, inspect `repeat ID --failed --dry-run` before deciding what to run again. Use `removals` alongside `outputs` when a change moves or deletes a source file.

Try [two refund checks](examples/refunds.json) with `flowfield-factory apply examples/refunds.json --allow-local` from this directory. For a full refund, `expr` reports zero with status 1. A command can declare `expect_exit` from 1 to 124 alongside nonempty `expect` to verify both the status and stdout. The default expected status is zero.

Build from the repository checkout so the offline viewer can embed the theme and logo from `web/src/theme.css` and `web/public/assets/flowfield.svg`. The resulting binary works by itself.

## Start with the preview

On the `experiment/rust-factory` branch, run these commands inside `factory/`. Have Docker running with the Alpine image available. The comparison makes no model calls.

```sh
cargo build --release --locked
docker pull alpine:3.22
./demo.command
```

The launcher uses its own store beside the script. Use `./demo.command list` and `./demo.command board` to revisit those runs. Open the local HTML file printed at the end. The panel works offline. The optional `./demo.command repair` creates a disposable Git fixture, calls a signed-in Codex CLI once and pauses for review. It also needs a local `python:3.13-alpine` image. Use the same launcher to answer the review. No personal checkout is involved.

For a source install over SSH with a configured GitHub key and a Rust toolchain, use this single command. It tracks the experiment branch. For a reproducible build use `--rev COMMIT` in place of the branch option.

```sh
CARGO_NET_GIT_FETCH_WITH_CLI=true cargo install --git ssh://git@github.com/flowfield-sh/flowfield-core.git --branch experiment/rust-factory --locked flowfield-factory
```

See [repeatable checks](docs/trials.md) and [sharing one controller](docs/controller.md). The project has no public binary release or automatic updater.

## Use the installed CLI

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

* `run --repo PATH --at HEAD --image IMAGE --output FILE -- PROGRAM ARG...` exports the specified Git commit and runs the argv in a fresh copy. With no repository, the working directory starts empty. `--at working` copies tracked files present on disk. Resolve unmerged index entries and review dirty inputs first. Pause edits while capturing. Git archive honors export attributes. Symlinks and submodules are unsupported.
* `plan FILE` validates the JSON schema, IDs, paths and dependency graph. `apply FILE` executes that graph. Each step has its own source copy. Declare dependencies with `needs`. Read private copies of predecessor files from `.inputs/STEP/artifacts/FILE`, or `.inputs/STEP/stdout` and `stderr`. Failure skips dependent work. Independent checks continue. Set `parallel` from 1 to 16 and a step's `resource` string for exclusive use among cooperating processes on this store.
* A step waiting for a busy `resource` stays queued without occupying a parallel slot. Set `resource_timeout_s` to bound the wait independently of execution. `show ID` includes the wait duration, queue position and last observed holder. Eligible waiters are served in arrival order per resource. A step that loses its parallel slot gives up its place. A timeout fails the step before launch.
* Use `"inputs":{"build":["artifacts/app.py"]}` to limit a step to selected evidence from direct dependencies, including artifacts and removals applied by `workspace_from`. An empty object keeps ordering only. Omitting `inputs` copies all predecessor evidence. See [independent checks](docs/studio.md).
* `run` and `apply` support `--detach` when your host allows background processes. Use `wait ID --seconds 30`, `show ID`, `logs ID STEP stderr`, `report ID` and `stop ID`. Detached launch confirms submission only. A step defaults to 300 seconds and checks combined log size against 32 MiB. A requested stop is asynchronous. Wait for the terminal state.
* `repeat ID` starts a new run on the stored snapshot. `compare A B --step ID --file artifacts/FILE` compares the selected content and shows the first differing line on smaller files. Equality does not imply either command passed. `logs ID STEP artifacts/FILE` reads verified evidence. Use the exact files for binary outputs.
* Exit code 0 indicates successful execution or inspection. Exit 1 means an unsuccessful run or expired wait. Exit 2 means the request could not be processed. Exit 3 means a decision is pending.

## Execution boundary

With `image`, the CLI resolves an already installed Docker image to its immutable ID. It runs as the caller's numeric user, disables network and new privileges, drops capabilities, uses a read-only root, and mounts only the individual work copy. Use a local Docker engine. No automatic pulls, graphical desktop, Docker socket or fallback to host execution. Use separate infrastructure for hostile code.

Host commands require `--allow-local`. They receive an isolated working copy and scratch HOME and TMPDIR. Snapshots omit Git history. Flowfield sets `GIT_CEILING_DIRECTORIES` for host commands and native workers so Git discovery stops before an enclosing repository. Tools can change their environment. Check the resulting behavior after applying a patch. They retain the operating system permissions of your account. They can access other files, use the network and launch windows. Only select them for trusted foreground programs. Keep child processes in the owned process group.

## Development

Run `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings` and `cargo test --locked`. Ordinary tests run offline after fetching dependencies and make no model calls. The [Flowfield skill](skills/flowfield/SKILL.md) documents the contract for a host agent.

## Native agents and questions

Run `flowfield-factory doctor` to find executables. Check sign-in and any quota before calling a native harness. Use `flowfield-factory skill` to print the included instructions. Place them in the selected host's skill directory as `flowfield/SKILL.md`. Keep existing skills intact.

```sh
flowfield-factory agent codex "Review total.py and explain how it treats refunds" --repo /path/to/fixture
```

Direct `agent` explicitly requests one native session. In a recipe declare `agent` with `harness` (codex, claude or pi), `prompt`, an optional `model` and optional `write`. Native agents run locally with their own authentication and permissions. They default to read-oriented tools. They can access more than the current directory. Use them only in trusted environments. For isolation, run the entire factory on a dedicated machine. A command's `image` applies only to that step.

Pass `--agents N` on apply or repeat to bound the number of declared native sessions. Default zero. This is separate from permitting host commands. It cannot police arbitrary work performed by a trusted program. Steps can include `expect` to require exact UTF-8 stdout with trailing line endings ignored. Missing or incorrect evidence fails the step regardless of exit status. A `question` pauses at a durable checkpoint and returns exit 3. `answer ID STEP TEXT` continues it and supplies TEXT to dependents as stdout. `--reject` records a declined decision and skips dependent work. Declined runs exit 1. This is a workflow decision in a trusted store. It grants no Git privileges.

The repair step can include `"unless":{"step":"reproduce","stdout":"900"}` when reproduce is a direct dependency. A match copies the unchanged declared files from the snapshot, skips the model and reports `reused: true`. A mismatch permits one authorized attempt. The downstream verifier runs on those same file names either way. No automated retry loop can spend through a failure. The allowance covers the maximum possible calls.

The [repair fixture](examples/repair.json) is an opt-in live exercise. It uses one Codex call and the installed Docker images python:3.13-alpine and alpine:3.22. Put [total.py](examples/total.py) at the root of an otherwise disposable Git repository and commit it there. Then use these commands from the factory directory.

```sh
flowfield-factory plan examples/repair.json
flowfield-factory apply examples/repair.json --repo /path/to/fixture --agents 1
flowfield-factory logs RUN_ID repair artifacts/total.py
flowfield-factory answer RUN_ID review 'Keep the verified fixture'
```

Each native step must report a completed answer. Captured token usage belongs to that step. Codex counts cached input inside input. Claude and Pi add disjoint cache components. Unknown counters and prices remain unknown. Harness-reported dollar values may be estimates. Outside conversations and nested model usage are outside the meter.

## Persistence and delivery

* `events ID` shows the sequence of durable state changes. A run record and its transitions are saved together with a single writer and atomic file replacement. The controller stores runs, content digests, workflow registrations and dispatch receipts on local disk. There is no daemon to install. A detached supervisor needs a host that allows a process to outlive its shell.
* If the supervisor is lost, inspect the run, its logs, the host workers and any containers named `ff-ID-STEP`. Verify they have exited and check for external effects. Only then use `recover ID --confirm-clean`. This refuses a live owner, closes the run as interrupted, preserves completed results and releases stale reservations. It neither kills nor retries a possibly live worker. `repeat` starts from the beginning. Only use it when replay is safe.
* `repeat ID --failed` verifies and reuses passed steps from a failed run, then retries failures and their skipped dependents. It refuses runs with an answered or declined question. An unreached question can still pause the new run. Add `--dry-run` to either form of `repeat` or to `recheck` for planned actions and required permissions. A preview starts no workers.
* `recheck ID` constructs a new recipe from the original run, replacing every successful native step with its recorded output names and BLAKE3 hashes. It requires all native steps to have passed. No additional native calls are allowed. All other commands and questions run again on the same snapshot. Check for external side effects and pass `--allow-local` again if needed. Preserve the original evidence in this store. A `saved` recipe step can also explicitly reference a previously passed step by `run`, `step` and a `hashes` map of retained names to reviewed digests.
* `board` writes the local run index. `report ID` rebuilds an individual static report with verified evidence. Use `show` for live state. Report contents include command arguments, prompts and file excerpts. Treat the entire store as private.
* Review a passed run with `--json show ID`. Use the full BLAKE3 hash under the chosen step's `evidence` for `export ID STEP artifacts/FILE NEW_FILE --hash HASH`. Delivery requires an exact match and a new path. For example, export `handoff artifacts/candidate.py` from the repair exercise to a separate file for code review. No automatic commits or deployment.
* `clean ID` removes scratch and working copies after completion. Check for undeclared changes first. Frozen source, retained artifacts, logs and reports remain. There is no automatic expiry or disk quota.
* `mcp ID` provides a read-only stdio connection for one run. Use it in an existing host when granting the full CLI would be excessive. The only tools are `run_status` and `read_output`. See [controller configuration](docs/controller.md).

## Extending the recipe

A command step can run any existing executable in the chosen environment. Keep dependencies in a locally provisioned image. Declare the executable and argv, named input steps, relative output files, resource, timeout and optional expected stdout. The consumer gets a private copy of each verified file. Inputs may contain untrusted text. Never evaluate them as shell commands. The examples use Python and shell programs through the same interface as a compiler or project test suite.

The implementation separates the versioned plan and run model, orchestration, command environments, native agent adapters, snapshot store, read projections and transport. Scheduling reuses the same run engine. The CLI is the control interface. The MCP server is a narrow projection. Replacing an adapter does not require a new planner, account or chat client.
