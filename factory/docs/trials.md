# Verify the runtime

From the `factory/` directory, use a Rust 1.90+ toolchain, Git and tar. The standard suite uses disposable directories and requires no model account.

## Repeatable checks

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

To focus on a specific behavior, pass the test name to `cargo test --locked`.

| Test | Expected behavior |
| --- | --- |
| `working_snapshot_refuses_conflicts_and_dangling_links` | Resolve the index or select a commit before running a command. |
| `input_selection_controls_both_copies_and_validates_names` | A selected file reaches the input directory and the workspace overlay. Other evidence stays behind. |
| `stale_review_cannot_consume_an_answer_or_run_the_next_step` | A changed file leaves the decision open. Restoring the exact bytes allows the review to continue. |
| `selective_retry_reuses_verified_outputs_and_requires_fresh_permission` | A failed prerequisite recovers without repeating a completed build. |
| `missing_input_is_not_a_worker_attempt` | Setup failure produces no worker usage event. |
| `schedule_and_retry` | Repeating a dispatch key returns the same job. |

## Check Docker separately

With a local Docker engine and a trusted cached Alpine 3.22 image, run the isolation and cancellation check.

```sh
cargo test --locked --test runtime docker_isolation_and_cancellation -- --ignored
```

For a complete example, follow [Connect steps](../../docs/tasks.mdx). The recipe creates a file, verifies it in another container and pauses for a decision. Use [Review and keep a result](../../docs/review.mdx) to see what the decision permits.
