# Check and hand off a candidate

Use the original run's report to decide whether a candidate deserves another check. Keep its source, outputs and measurements together. A new verification run can use a different test suite and still identify the exact files it received.

## Working with revisions

A workstream is a named set of references to existing runs. It never takes ownership of execution. A run can belong to more than one stream. Adding the same ID twice is harmless. Use simple alphanumeric names, dashes and underscores.

```sh
flowfield-factory stream Editor BUILD_ID REVIEW_ID CHECK_ID
flowfield-factory stream Editor
flowfield-factory --json usage Editor > editor-usage.json
flowfield-factory board --refresh
```

The board links the streams and individual reports. Refresh rebuilds inactive reports from verified evidence, skipping live owners. The index is a local snapshot. The static output embeds the Core mark, theme colors and up to 4 MiB of retained PNGs per report. It never launches a window or serves a port.

The usage export has `kind: flowfield.usage`, `version: 1`, a stream name and an events array. The stable event ID is the run ID plus the producing step ID, separated by a slash. Each finalized attempt records state, start and duration in milliseconds, harness, requested model if specified, input, output, cached input and any reported USD cost. Input already includes cached tokens. Missing measurements are null. A reused result incurs no new agent attempt. Consumers combining streams must deduplicate by event ID. Retain unknown cost separately from known zero. No prompts, code, actor names, raw logs or filesystem paths are included. The export still contains private operational data.

## Independent verification

Use `flowfield-factory --json pin RUN_ID build --as candidate` to generate a `saved` step for the declared files and removal records of a passed run. The command verifies each file, omits diagnostics and logs, and prints the complete step to insert into a new recipe. Check the names and hashes before using it. The original store remains necessary. A manually specified step can also use a `saved` input from a prior run. Pin only the files needed for the next operation. Use their complete BLAKE3 values from the original review. Set `workspace_from` to a direct predecessor. Its declared files are placed over the current private source copy, preserving the snapshot and earlier results. Files stay in the copy unless a selected removal explicitly identifies them. Put the trusted verification script in the frozen source. With `protect_snapshot` set to true, any collision with an existing file fails the step before the command starts. Use this mode for an independent check repository. Keep it off for an intentional replacement of application source. It does not prevent changes once the command runs.

```json
{
  "version": 1,
  "title": "Check an earlier build",
  "steps": [
    {
      "id": "candidate",
      "saved": {
        "run": "REPLACE_WITH_RUN_ID",
        "step": "build",
        "hashes": {"artifacts/app.py": "REPLACE_WITH_REVIEWED_HASH"}
      }
    },
    {
      "id": "verify",
      "needs": ["candidate"],
      "inputs": {"candidate": ["artifacts/app.py"]},
      "workspace_from": "candidate",
      "protect_snapshot": true,
      "image": "python:3.13-alpine",
      "command": ["python", "check.py"],
      "diagnostics": ["failure.txt"]
    }
  ]
}
```

The `inputs` map selects the exact evidence copied under `.inputs` and which artifacts are overlaid. Omit the map to receive all direct dependencies, including logs and diagnostics. Use `{}` for ordering alone. A selected file must exist, even when it was optional for its producer. A step with `unless` needs the condition’s `stdout` in its selection. The step still receives its own source tree. Host processes retain their normal permissions.

Use `outputs` for mandatory files from a successful command. Use `diagnostics` for optional evidence such as screenshots and traces. Diagnostics are also collected on failure where available. Each is limited to 16 MiB. They are excluded from the workspace overlay and delivery. A missing diagnostic never replaces the real exit status. A failed step still blocks dependents. Keep relevant logs and images private.

## Verify a rename

For a Git snapshot containing `old.txt`, declare both sides of the change. Save the following recipe and run it with `apply move.json --repo .` and a cached Alpine image.

```json
{
  "version": 1,
  "title": "Move a file",
  "steps": [
    {
      "id": "move",
      "image": "alpine:3.22",
      "command": ["mv", "old.txt", "new.txt"],
      "outputs": ["new.txt"],
      "removals": ["old.txt"]
    },
    {
      "id": "check",
      "needs": ["move"],
      "inputs": {"move": ["artifacts/new.txt", "removals/old.txt"]},
      "workspace_from": "move",
      "image": "alpine:3.22",
      "command": ["sh", "-ec", "test -f new.txt && test ! -e old.txt"]
    }
  ]
}
```

Each removal names a regular file in the frozen source. It must be absent when the command or worker finishes. The removal record contains the original file’s BLAKE3 digest. A workspace overlay removes a file only in the consumer’s private copy and only if its bytes still match. Missing or changed targets fail preparation. Protected overlays reject removals. For an independent test tree that never contained the old file, select only the new artifacts.

## Handing off a complete directory

```sh
flowfield-factory --json bundle CHECK_ID candidate
flowfield-factory bundle CHECK_ID candidate --to ./review-copy --hash REVIEWED_HASH
```

Review all file names, content digests and the `removals` map first. A bundle binds removals into the review hash and copies only the declared output files. It never deletes files at the destination. A removal-only change can be reviewed and pinned but has no directory to deliver. The bundle digest binds them to the specific run and producing step. A passed run is required. Delivery verifies each file again during staging and publishes the complete directory with a single exclusive rename. Existing destinations, including empty directories, are refused. The parent directory must already exist on a filesystem supporting that operation. The bundle contains ordinary data files. It does not preserve executable modes, create a Git commit or update a live checkout.

Run the [repeatable checks](trials.md#repeatable-checks) to exercise input selection, retry and delivery.
