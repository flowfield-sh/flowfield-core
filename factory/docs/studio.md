# Iterating on a project with Flowfield

The 0.3.1 preview was exercised on two disposable Git projects. A desktop agent coordinated eight native Codex sessions, including two read-only specialist reviews. The designer, technical director, finance and platform roles were simulated. Review feedback entered the next recipe as verified output, and each scope decision was recorded before continuing. No product deployment or external human approval was involved.

## What changed during testing

| Project | Observation | Change and independent check |
| --- | --- | --- |
| Offline WebGL editor | The preview kept its last good shader on a compile error, but a reload changed the paused image. Changing presets discarded drafts. | Per-preset recovery, an exact time control and a portable workspace. An invalid draft at 4.25 seconds survived reload. PNG exports before and after were byte-identical. |
| Offline WebGL editor | The artist wanted to adjust the image without editing code. | Hue and saturation controls. Headless Chromium verified that the image changed, then returned to its original bytes on reset. |
| Usage console | The initial import could mix sample data into a real report. A spreadsheet-safe export could rewrite an event ID. A slow month change could apply a budget to the wrong period. | A persistent empty mode, a lossless archive and disabled stale saves. A separate browser check delayed a month response and exercised archive conflicts and restart. |
| Usage console | Real workers reported tokens without dollar costs. A second import needed to preserve identity across streams. | A separate usage view imported all eight worker events. Duplicates were skipped, a conflict rolled back the batch and invoice totals stayed unchanged. |
| Usage console | A phone screenshot showed clipped data even though the page fit. | An offline command changed the narrow layout. The final check measured the table and page at 320, 375 and 390 pixels. |

The 18 runs include three failed editor checks. The first exposed the lost frame. A later script read a text label after it became a numeric input. Another hit the original 5.5-second download deadline. Reading the actual numeric value and allowing 13.5 seconds for headless downloads resolved those test problems. The checks remain separate from the implementation receipts. A rate-limited native request recovered inside the existing supervisor timeout.

## More rounds with independent checks

Three further rounds on each project added seven Codex sessions, including a correction after a failed browser check. Of 16 additional runs, 13 passed. Two failed because an assertion assumed the exact viewport width or wording of an empty state. The third caught a real race.

- The editor needed wide and square PNGs, a choice of margins or full bleed, and a portable record of that choice. The same paused square image survived a window resize, a broken draft and a workspace export and import with local storage cleared. The test compared the bytes of downloaded PNGs.
- The usage console needed individual step details, filters and downloadable exceptions. A probe with more cached tokens than total input exposed silent clamping. New invalid batches now roll back. Existing anomalies retain their original counts and a warning. Another import between review and download made an export include an unseen row. Downloading the displayed rows fixed the mismatch. Repeating the concurrent import verified the original two rows.

The hard part for the coordinating agent was moving the exact candidate between different checks. A command now produces the recipe step directly. A separate setup guard keeps an incoming candidate from overwriting a verification script. Neither operation establishes that the candidate itself is safe to run.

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

Use `flowfield-factory --json pin RUN_ID build --as candidate` to generate a `saved` step for the declared files of a passed run. The command verifies each file, omits diagnostics and logs, and prints the complete step to insert into a new recipe. Check the names and hashes before using it. The original store remains necessary. A manually specified step can also use a `saved` input from a prior run. Pin only the files needed for the next operation. Use their complete BLAKE3 values from the original review. Set `workspace_from` to a direct predecessor. Its declared files are placed over the current private source copy, preserving the snapshot and earlier results. Files absent from the overlay stay in the copy. This does not represent deletions. Put the trusted verification script in the frozen source. With `protect_snapshot` set to true, any collision with an existing file fails the step before the command starts. Use this mode for an independent check repository. Keep it off for an intentional replacement of application source. It does not prevent changes once the command runs.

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
      "workspace_from": "candidate",
      "protect_snapshot": true,
      "image": "python:3.13-alpine",
      "command": ["python", "check.py"],
      "diagnostics": ["failure.txt"]
    }
  ]
}
```

Use `outputs` for mandatory files from a successful command. Use `diagnostics` for optional evidence such as screenshots and traces. Diagnostics are also collected on failure where available. Each is limited to 16 MiB. They are excluded from the workspace overlay and delivery. A missing diagnostic never replaces the real exit status. A failed step still blocks dependents. Keep relevant logs and images private.

## Handing off a complete directory

```sh
flowfield-factory --json bundle CHECK_ID candidate
flowfield-factory bundle CHECK_ID candidate --to ./review-copy --hash REVIEWED_HASH
```

Review all file names and content digests first. The bundle digest binds them to the specific run and producing step. A passed run is required. Delivery verifies each file again during staging and publishes the complete directory with a single exclusive rename. Existing destinations, including empty directories, are refused. The parent directory must already exist on a filesystem supporting that operation. The bundle contains ordinary data files. It does not preserve executable modes, create a Git commit or update a live checkout.

## Coverage

Run the [standard checks](trials.md#repeatable-checks). macOS ARM64 exercised native Codex, Docker and offline browser checks. Linux ARM64 exercised a release build and the model-free suite inside an offline Git-equipped container. The Docker daemon test ran separately on macOS. These exercises do not establish compatibility with physical phones, a remote fleet or other live model providers.
