# Build and test Flowfield

The Rust crate builds the `flowfield` CLI for macOS and Linux. See the [human guide](../docs/) for [installation and updates](../docs/installation.mdx), [how Flowfield works](../docs/concepts.mdx) and the [glossary](../docs/glossary.mdx).

## Build from the checkout

Use Rust 1.90 or later. Run these commands in `factory/`. The report embeds the theme and logo from `../web/` at compile time.

```sh
cargo build --release --locked
target/release/flowfield --version
target/release/flowfield plan examples/site.json
```

## Examples

- [Package a static site](examples/site.json) and check the archive in a separate container.
- [Prepare an issue review](examples/issue-review.json) from a typed event. See the [trigger guide](../docs/automation.mdx).
- [Capture a GitHub issue](examples/github-issue.py) with the caller’s GitHub CLI and reuse the saved step.
- [Check a conditional repair](examples/repair.json) with an installed Codex worker. See the fixture setup below before running it.

See [repeatable checks](docs/trials.md) and [sharing one controller](docs/controller.md).

Use `--json` for structured output. The default store is `~/.flowfield`. See [repository setup](../docs/repository.mdx) for a private store in a checkout. Keep the store private and on a local filesystem. Only use trusted recipes. Artifacts, commands and local logs can contain sensitive material. Never pass secrets as command arguments or include sensitive files in snapshots.

## Operations

* `capture NAME` stores up to 16 MiB of stdin. Use `--check-json` for a JSON syntax check. `pin ID capture` produces a reusable step. In a recipe, `"capture":true` with `outputs` takes files directly from the source snapshot.
* Compare `bundle` results by `content_hash` across runs. For delivery use the `hash` bound to the selected run and step.

* `run --repo PATH --at HEAD --image IMAGE --outputs FILE -- PROGRAM ARG...` exports the specified Git commit and runs the argv in a fresh copy. With no repository, the working directory starts empty. `--at working` copies tracked files present on disk. Resolve unmerged index entries and review dirty inputs first. Pause edits while capturing. Git archive honors export attributes. Symlinks and submodules are unsupported.
* `plan FILE` validates the JSON schema, IDs, paths and dependency graph. `apply FILE` executes that graph. Each step has its own source copy. Declare dependencies with `needs`. Read private copies of predecessor files from `.inputs/STEP/artifacts/FILE`, or `.inputs/STEP/stdout` and `stderr`. Failure skips dependent work. Independent checks continue. Set `parallel` from 1 to 16 and a step's `resource` string for exclusive use among cooperating processes on this store.
* SQLite records a project’s named reservations and queue order. A step waiting for a busy `resource` stays queued without occupying a parallel slot. Set `resource_timeout` to bound the wait independently of execution. `show ID` includes the wait duration, queue position and last observed holder. Eligible waiters are served in arrival order per resource. A step that loses its parallel slot gives up its place. A timeout fails the step before launch.
* Use `"inputs":{"build":["artifacts/app.py"]}` to limit a step to selected evidence from direct dependencies, including artifacts and removals applied by `workspace_from`. An empty object keeps ordering only. Omitting `inputs` copies all predecessor evidence except truncated logs. See [independent checks](docs/studio.md).
* `run` and `apply` support `--detach` when your host allows background processes. Use `wait ID --seconds 30`, `show ID`, `logs ID STEP stderr`, `report ID` and `stop ID`. Detached launch confirms submission only. Steps run without a time limit unless you set `--timeout SECONDS` on `run` or `agent`, or `timeout` in a recipe or environment. Use `logs ID STEP --follow` to follow output. Each log keeps the last 4 MiB by default. Set `log_bytes` to change the limit. A requested stop is asynchronous. Wait for the terminal state.
* `repeat ID` starts a new run on the stored snapshot. `compare A B --step ID --file artifacts/FILE` compares the selected content and shows the first differing line on smaller files. Equality does not imply either command passed. `logs ID STEP artifacts/FILE` reads verified evidence. Use the exact files for binary outputs.
* Exit code 0 indicates successful execution or inspection. Exit 1 means an unsuccessful run or expired wait. Exit 2 means the request could not be processed. Exit 3 means a decision is pending.

## Execution boundary

With `image`, the CLI resolves an already installed Docker image to its immutable ID. It runs as the caller's numeric user, disables network and new privileges, drops capabilities, uses a read-only root, and mounts only the individual work copy. Use a local Docker engine. No automatic pulls, graphical desktop, Docker socket or fallback to host execution. Use separate infrastructure for hostile code.

Host commands require `--allow-local`. They receive an isolated working copy and scratch HOME and TMPDIR. Snapshots omit Git history. Flowfield sets `GIT_CEILING_DIRECTORIES` for host commands and native workers so Git discovery stops before an enclosing repository. Tools can change their environment. Check the resulting behavior after applying a patch. They retain the operating system permissions of your account. They can access other files, use the network and launch windows. Only select them for trusted foreground programs. Keep child processes in the owned process group.

## Development

From the repository root, `make setup` installs dependencies and `make release-check` checks the local build. In `factory/`, run `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings` and `cargo test --locked`. Run `python3 tests/service.py target/release/flowfield` for the loopback service and MCP checks. With Chromium and the Playwright dependency from `web/` installed, `node tests/admin.cjs target/release/flowfield` checks the live panel in two browser sessions. Ordinary tests run offline after fetching dependencies and make no model calls. The [Flowfield skill](skills/flowfield/SKILL.md) documents the contract for a host agent.

## Native agents and questions

Run `flowfield doctor` to find executables. Check sign-in and any quota before calling a native harness. Use `flowfield skill` to print the included instructions. Place them in the selected host's skill directory as `flowfield/SKILL.md`. Keep existing skills intact.

```sh
flowfield agent codex "Review the packaging scripts and report missing inputs" --repo /path/to/fixture
```

Direct `agent` explicitly requests one native session. In a recipe declare `agent` with `harness` (codex, claude or pi), `prompt`, an optional `model` and optional `write`. Native agents run locally with their own authentication and permissions. They default to read-oriented tools. They can access more than the current directory. Use them only in trusted environments. For isolation, run the entire factory on a dedicated machine. A command's `image` applies only to that step.

Pass `--agents N` on apply or repeat to bound the number of declared native sessions. Default zero. This is separate from permitting host commands. It cannot police arbitrary work performed by a trusted program. Steps can include `expect` to require exact UTF-8 stdout with trailing line endings ignored. Missing or incorrect evidence fails the step regardless of exit status. A `question` pauses at a durable checkpoint and returns exit 3. `answer ID STEP TEXT` continues it and supplies TEXT to dependents as stdout. `--decision decline` records a declined decision and skips dependent work. Declined runs exit 1. This is a review decision in a trusted store. It grants no Git privileges.

The repair step can include `"unless":{"step":"reproduce","stdout":"900"}` when reproduce is a direct dependency. A match copies the unchanged declared files from the snapshot, skips the model and reports `reused: true`. A mismatch permits one authorized attempt. The downstream verifier runs on those same file names either way. No automated retry loop can spend through a failure. The allowance covers the maximum possible calls.

The [repair fixture](examples/repair.json) is an opt-in live exercise. It uses one Codex call and the installed Docker images python:3.13-alpine and alpine:3.22. Put [total.py](examples/total.py) at the root of an otherwise disposable Git repository and commit it there. Then use these commands from the factory directory.

```sh
flowfield plan examples/repair.json
flowfield apply examples/repair.json --repo /path/to/fixture --agents 1
flowfield logs RUN_ID repair artifacts/total.py
flowfield answer RUN_ID review 'Keep the verified fixture'
```

Each native step must report a completed answer. Captured token usage belongs to that step. Codex counts cached input inside input. Claude and Pi add disjoint cache components. Unknown counters and prices remain unknown. Harness-reported dollar values may be estimates. Outside conversations and nested model usage are outside the meter.

## Persistence and delivery

* `events ID` shows the sequence of state changes. Each checkpoint commits the run, steps, evidence hashes, decisions and usage together in `history.sqlite3`. Snapshots, logs, artifacts and reports stay on disk. Stop writers and back up the entire home, including the database. A detached supervisor needs a host that allows a process to outlive its shell.
* If the supervisor is lost, inspect the run, its logs, the host workers and any containers named `ff-ID-STEP`. Verify they have exited and check for external effects. Only then use `recover ID --confirm-clean`. This refuses a live owner, closes the run as interrupted, preserves completed results and releases stale reservations. It neither kills nor retries a possibly live worker. `repeat` starts from the beginning. Only use it when replay is safe.
* `repeat ID --failed` verifies and reuses passed steps from a failed run, then retries failures and their skipped dependents. It refuses runs with an answered or declined question. An unreached question can still pause the new run. Add `--dry-run` to any repeat command for planned actions and required permissions. A dry run starts no workers.
* `repeat ID --reuse-agents` constructs a new recipe from the original run, replacing every successful native step with its recorded output names and BLAKE3 hashes. It requires all native steps to have passed. No additional native calls are allowed. All other commands and questions run again on the same snapshot. Check for external side effects and pass `--allow-local` again if needed. Preserve the original evidence in this store. A `saved` recipe step can also explicitly reference a previously passed step by `run`, `step` and a `hashes` map of retained names to reviewed digests.
* `flowfield` opens the [dashboard](../docs/metrics.mdx) in an interactive terminal. Use `flowfield --no-open` for the URL. `service status` checks the background process. `report ID --summary` exports one outcome. `dashboard --export` writes a static history.
* `report ID` rebuilds an individual static report with verified evidence. Use `show` for live state. Report contents include command arguments, prompts and file excerpts. Treat the entire store as private.
* Review a passed run with `--json show ID`. Use the full BLAKE3 hash under the chosen step's `evidence` for `export ID STEP artifacts/FILE NEW_FILE --hash HASH`. Delivery requires an exact match and a new path. For example, export `handoff artifacts/candidate.py` from the repair exercise to a separate file for code review. No automatic commits or deployment.
* `clean ID` removes scratch and working copies after completion. Check for undeclared changes first. Frozen source, retained artifacts, logs and reports remain. There is no automatic expiry or disk quota.
* `mcp ID` provides `run_status`, `read_output` and `read_logs` for one run. Project clients can opt into execution. For example, `mcp --tools read,dispatch` adds the ability to start registered recipes. [Configure MCP](../docs/mcp-integration.mdx).

## Keep a recipe

Use `flowfield recipes --registered` for work the controller can start on the original snapshot. Different request keys may run concurrently. `flowfield project --parallel N` shares capacity across runs. A named `resource` gives one step exclusive access while it runs.

Use `flowfield recipes --examples` to browse built-in plans. Save a reviewed file with `flowfield save NAME FILE`. Inspect it with `flowfield plan @NAME`. Another session in the same store can apply it to another commit. [Share recipes in Git](../docs/recipes.mdx) when a check belongs to a team.

## Extending the recipe

A command step can run any existing executable in the chosen environment. Keep dependencies in a locally provisioned image. Declare the executable and argv, named input steps, and relative output files. Set a resource, timeout or expected stdout if needed. The consumer gets a private copy of each verified file. Inputs may contain untrusted text. Never evaluate them as shell commands. The examples use Python and shell programs through the same interface as a compiler or project test suite.

The implementation separates the versioned plan and run model, orchestration, command environments, native agent adapters, snapshot store, read projections and transport. Scheduling reuses the same run engine. The service handles live inspection, launch and decisions. The CLI also works directly on a local store. MCP exposes the tools selected by the caller. Replacing an adapter does not require a new planner, account or chat client.

## Dashboard development

The local service embeds the React client in the executable. Edit `web/panel/` from the repository root, run `pnpm --dir web build:panel` and commit the generated `factory/src/admin.js` with its source. Run `pnpm --dir web check:panel` to check the bundle. The service streams change notifications to connected tabs. The standalone HTML export has its own read-only viewer.
