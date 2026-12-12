# Rust factory trials

The experiment tests whether a coding agent can use individual operations, leave behind inspectable outcomes, and let a different session continue. All live trials used disposable inputs on a Mac. The evidence below describes these exercises only.

| Trial | What happened | Change or conclusion |
| --- | --- | --- |
| Codex as the person operating the CLI | A separate ephemeral session read the skill, reproduced a refund error at Git HEAD, fixed the working file and compared the two copies. The outputs were 1500 and 900. Both exited zero. | Added exact stdout assertions. An exit code alone missed the defect. |
| Docker with no desktop access | The default recipe built two candidate files in parallel and checked both in a third container. The isolation probe found no default route, display, user home mount or Docker socket. | Names of network interfaces alone were misleading. The test checks routes and mounts. Timeout cleanup also checked that the named container disappeared. |
| Codex as a supervised worker | A Docker reproduction led to one native repair, a new Docker verifier, a durable decision and a final copy. The verifier checked the original example, a mixed sequence and empty input. The retained file and handed-off file matched byte for byte. | The first trial used 75,721 worker tokens and 48.505 seconds of wall time, including 27.926 seconds waiting for a simulated answer. Cached input was counted once. No dollar price was supplied. |
| New Codex session reading the result | Initial unattended MCP reads could not obtain client approval. After adding read-only annotations a fresh session used five tool calls to recover the change, exact verification output, artifact and token count. | Keep the CLI for orchestration. Expose a small MCP surface for run-scoped inspection. No persistent client changes were necessary. |
| Conditional repair | The amended recipe skipped the native session on a correct snapshot. On the broken commit a new worker used 57,089 tokens. The full run took 35.094 seconds with 12.678 seconds at the decision. | Verify both paths independently. A declined decision is distinct from a technical failure. |
| Provider unavailable | The packaged recipe hit model capacity. The provider suggested a retry beyond the step deadline. The operator stopped the job. | Added `recheck ID`. It pins all successful native outputs from a previous run by digest, copies them into a fresh run and executes the remaining steps again. The independent verification reached a new decision in 423 ms with no model call. Altered evidence blocks further work. |
| Team handoff | A temporary loopback OpenSSH server used local keys, a forced command, no forwarding and a private store. A viewer could inspect and could not dispatch. An operator dispatched, disconnected, reattached, retried the same key and fetched a file. | One run was created. The digest matched, a second write was refused and the test server was stopped. This exercises the transport on one machine. |
| Results panel | Offline headless Chromium followed a board link, expanded an actual repair and read the saved code at 1100 and 390 pixels. | Present decision time, tokens and verification evidence before the timeline. The viewer opens only on request. |

## Repeatable checks

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo test --locked --test runtime docker_isolation_and_cancellation -- --ignored
```

The last test requires Docker and a cached Alpine 3.22 image. The ordinary tests cover snapshot independence, cycles, failure propagation, timeouts, stop, assertions, decisions, replay, stale reservations, scheduling, gateway permissions, MCP scope, output validation, delivery and cleanup. Harness event parsers use local samples. Live Codex requests are opt-in via the repair demonstration. Claude Code and Pi have parser coverage only. Native prices can be missing. The outer host's token consumption is outside the worker total.

## Boundaries

The preview targets local macOS and Linux, with macOS and Linux ARM64 exercised. See [studio trials](studio.md) for the follow-up runs. Persistent state survives process exits. A running process cannot survive every host policy or reboot. The controller records incomplete work and supports manual recovery. The scheduler needs an external timer. The preview does not include a hosted service, an automatic Git merge, a managed fleet, virtual machines, signed binary distribution or per-user billing enforcement. Native sessions use local permissions and provider authentication. Use container commands or a dedicated controller for work that must stay off the desktop.
