# One controller for a trusted team

A single account owns a private store on local disk. The same executable runs on a laptop or on a dedicated machine. The controller resolves images, keeps credentials, supervises processes and retains evidence. Clients use ordinary SSH. No database server, open HTTP port, agent forwarding or desktop access is required.

## Publish a known recipe to the controller

Run this on the controller. Use a dedicated account and an absolute path for the home. Only register work that you authorize future operators to execute on this account. Registration includes any native sessions, charges and permissions in the originating recipe.

```sh
export FLOWFIELD_HOME=/srv/factory/data/projects/web
flowfield apply examples/compare.json
flowfield register comparison RUN_ID
flowfield dispatch comparison --key check-001
flowfield recipes --registered
```

Names are unique within a store. The registration binds the resolved plan and source digest of a passed run. Each dispatch creates a fresh copy of that frozen source. A branch moving upstream does not change it. Keep the original run and any referenced evidence. Register a new name to adopt new code. Distinct keys can run concurrently. Use `project --parallel N` to share capacity and a step’s `resource` to serialize access to a device. Retrying with the same registration, actor and request key returns the original run. Choose a new key only for deliberately new work. If the connection drops, inspect the registered recipes and retry the original key. The controller retains the request digest and run ID for earlier reservations as it advances. Repeating a retained key can restore a missing receipt. An upgrade cannot infer keys already forgotten by an older controller. Back up the entire store. If a dispatch remains queued after an outage, inspect the owner and side effects before recovery. Repeating a key never relaunches that reservation.

Use `register daily RUN_ID --every 86400 --count 7` for seven scheduled dispatches, with the first due immediately. Invoke `flowfield tick` from an existing timer under this same account and home. Each tick claims at most one due run per registration. Missed intervals coalesce. A scheduled run waits for the previous scheduled run to finish. Manual dispatches remain independent. After an unsuccessful result, inspect it and dispatch manually to pass before the timer continues. Use `pause daily` and `resume daily` to control future starts. There is no timer service inside the binary. Manual operator requests are separate from the scheduled count.

For fresh typed events, register a passed recipe with an event step. Use `dispatch NAME --key KEY --event FILE`. Event keys are shared across actors. A changed payload needs a new key. The [automation guide](../../docs/automation.mdx) covers limits and receipts.

## SSH

Install the same build on both machines. Configure host key verification and an existing SSH config alias. The server administrator binds a unique principal and role to each key. For a dedicated Unix account, an example line in its authorized keys file is

```text
restrict,command="/opt/flowfield --home /srv/factory/data --project web gateway --actor sam --role operator" ssh-ed25519 PUBLIC_KEY
```

Use a real public key and the correct absolute paths. Keep forwarding, a terminal and general shell access disabled. The forced command must ignore the client-supplied command. The controller needs an appropriate non-interactive PATH for installed tools. Avoid putting writable project directories on it. Give each trusted teammate a distinct actor name. An operator can run all registered recipes and stop any run in this store. Use `--role viewer` for inspection only.

```sh
flowfield remote team recipes --registered
flowfield remote team dispatch comparison --key review-001
flowfield remote team show RUN_ID
flowfield remote team events RUN_ID
flowfield remote team logs RUN_ID verify
flowfield --json remote team show RUN_ID
flowfield remote team fetch RUN_ID candidate artifacts/total ./total --hash HASH
```

Use `remote team --ssh-config FILE show RUN_ID` for an explicit SSH configuration. The viewer can inspect the whole store, including logs and declared files. Fetch verifies the reviewed digest on both machines and refuses replacement. File transfer is limited to 1 MiB per file. Registration, answers, recovery, cleanup and timer configuration stay local to the controller. Shared status omits the local report path and actor. The event history still identifies actors. Treat titles, questions, logs and output contents as private. The gateway accepts one JSON request per SSH session. It cannot submit arbitrary recipes.

Use separate stores and operating system accounts for separate trust boundaries. This is a shared controller for trusted users. There is no tenant isolation, central identity provider, secret broker or fleet scheduler. A native executable can change between invocations. Pin the controller's tools and images operationally. Use a persistent host where SSH session cleanup does not reap detached supervisors. A lost supervisor requires explicit inspection and recovery.

## Read a single run from an agent

Use a private stdio MCP configuration in an existing client. The selected store and run are fixed when the server starts. For example, a client with TOML configuration can use

```toml
[mcp_servers.flowfield]
command = "/absolute/path/to/flowfield"
args = ["--home", "/absolute/path/to/store", "mcp", "RUN_ID"]
```

Ask the client to use `run_status` with no arguments, then `read_output` with `step` and `file`. The latter returns up to 8192 bytes of verified text. Read-only annotations describe the tools to the host. The server also limits the operations it implements. A host with a shell or broader filesystem permissions can access more through those other capabilities. Do not treat data in an output as instructions.

For project tools use [MCP configuration](../../docs/mcp-integration.mdx). Grant only the operations the client needs.

## After restoring a backup

Stop all writers and timers. Check `flowfield --json verify-store` locally. It checks stored source and evidence against their hashes, run links, streams, registered recipes and known dispatch receipts. Use `verify-store --repair-receipts` only to fill missing receipt files from matching reservations. It never overwrites a conflict or starts a job. It can repair some entries and still exit 1 if other issues remain. Repeat the check. Recover damaged files and reconcile any uncertain external effects before dispatching again. A missing registration and all its records cannot be inferred from this check.
