---
name: flowfield
description: Use Flowfield for reproducible command runs, comparing experiments, supervised parallel work and preserving verifiable evidence. Skip routine questions and small direct edits.
---

Start with the smallest useful operation. Use the installed `flowfield-factory` or the binary path supplied by the user. Put `--json` before commands. Read `--help` for version-specific options. Record the returned run ID even on failure.

* Use `run --image alpine:3.22 -- COMMAND ARG...` with an available local image. No network or GUI is available in the container. A missing image is a blocker. Never switch to a host process as a workaround.
* Use `--allow-local` only for trusted, authorized host execution. A private directory does not prevent a desktop window. Keep checks headless. Commands start empty unless given `--repo /absolute/git/root --at HEAD`. Use `--at working` for tracked edits. Untracked files are omitted.
* Declare important relative files with repeated `--output FILE`. Request a bounded `--timeout SECONDS`. Pass argv directly. Avoid a trailing log reader masking a failing exit.
* Use `--detach` for long runs under a persistent owner, then `wait ID --seconds 30`, `show ID`, or `stop ID`. Use `logs ID run` and `logs ID run stderr` to inspect only what is relevant. Replace run with a recipe step ID as needed.
* `repeat ID` reuses the frozen inputs. `compare LEFT RIGHT` compares stdout by default. Try `--file artifacts/FILE` for a declared output. Check both statuses and the identity of the tested source before claiming success.
* `plan recipe.json` validates without launching. Inspect all steps before `apply recipe.json`. Steps have independent work directories. Dependencies supply files under .inputs/STEP/artifacts/FILE and streams under .inputs/STEP/stdout and stderr.
* Lead with the answer, link the exact report, and name incomplete checks or missing evidence. Reports can show private logs. Never upload them or merge, release or deploy work without authorization.
* Add `--expect TEXT` to check a known answer even when the process exits successfully. For workflows use the step's `expect` field.
* Use `doctor` for local binary discovery. A direct `agent codex|claude|pi PROMPT` launches a native local session, with optional `--model`, `--write`, and `--output FILE`. Only delegate when permitted. Recipes require an explicit `--agents N` allowance. Agent login and quota are separate from the surrounding chat.
* When state is waiting (exit 3), give the exact question to the user. On reply, `answer ID STEP TEXT` continues the run. Add `--reject` to decline. A pending decision does not authorize delivery.
