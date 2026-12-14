import React, { useState, useRef, useEffect } from "react";
import {
  Table,
  Pager,
  href,
  Fields,
  State,
  Duration,
  project,
  fmt,
  money,
  cap,
  Stamp,
  RunLink,
  RecipeLink,
  src,
  access,
  api,
  download,
} from "./shared";
import { Runs, Usage } from "./lists";
function StepLink({ route, id }) {
  return (
    <a
      href={href(route, route.view, {
        id: route.id,
        scope: route.scope,
        step: id,
      })}
    >
      {id}
    </a>
  );
}
function operation(s) {
  if (s.agent) return ["Agent", s.agent.harness];
  if (s.question) return ["Review", "—"];
  if (s.event) return ["Event", "—"];
  if (s.capture) return ["Capture", "—"];
  if (s.saved) return ["Saved files", "—"];
  return ["Command", s.image ? "Docker" : "Host"];
}
function Steps({ data, route }) {
  const run = data.run;
  return (
    <section>
      <h2>Steps</h2>
      <Table
        headers={[
          "Step",
          "Operation",
          "Environment",
          ...(run ? ["State", "Duration"] : ["Depends on", "Outputs"]),
        ]}
        rows={data.steps.rows.map(({ definition: s, result: o }) => [
          s.id,
          <StepLink route={route} id={s.id} />,
          ...operation(s),
          ...(o
            ? [
                <State value={o.state} />,
                <Duration
                  value={o.elapsed_ms}
                  state={o.state}
                  at={data.received}
                />,
              ]
            : [s.needs.join(", ") || "—", s.outputs.length || "—"]),
        ])}
      />
      <Pager route={route} data={data.steps} field="steps" name="Steps" />
    </section>
  );
}
function LiveOutput({ scope, id, step, worker }) {
  const [file, select] = useState(worker ? "stderr" : "stdout");
  const [paused, pause] = useState(false);
  const [result, set] = useState({ text: "", skipped: 0 });
  const box = useRef(null);
  const cursor = useRef(null);
  useEffect(() => {
    if (paused) return;
    let stopped = false,
      timer;
    async function read() {
      try {
        const v = await api(
          { scope },
          {
            op: "log_tail",
            id,
            step,
            file,
            cursor: cursor.current,
            bytes: 32768,
          },
        );
        if (stopped) return;
        cursor.current = v.cursor;
        set((prev) => ({
          text: ((v.skipped_bytes ? "" : prev.text) + v.text).slice(-65536),
          skipped: prev.skipped + v.skipped_bytes,
          done: v.done,
        }));
        if (v.done) return;
      } catch (error) {
        if (stopped) return;
        set((prev) => ({ ...prev, error: error.message }));
      }
      timer = setTimeout(read, 400);
    }
    read();
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  }, [scope, id, step, file, paused]);
  useEffect(() => {
    if (!paused && box.current)
      box.current.scrollTop = box.current.scrollHeight;
  }, [result.text, paused]);
  return (
    <section className="live-output">
      <div className="row">
        <h2>Live output</h2>
        <select
          aria-label="Log stream"
          value={file}
          onChange={(e) => {
            cursor.current = null;
            set({ text: "", skipped: 0 });
            select(e.target.value);
            pause(false);
          }}
        >
          {!worker && <option value="stdout">stdout</option>}
          <option value="stderr">stderr</option>
        </select>
        <button onClick={() => pause(!paused)}>
          {paused ? "Resume" : "Pause"}
        </button>
        {result.skipped > 0 && (
          <small>{fmt(result.skipped)} bytes omitted</small>
        )}
      </div>
      {result.error && <p role="alert">{result.error}</p>}
      <pre
        ref={box}
        tabIndex={0}
        onScroll={(e) => {
          const el = e.currentTarget;
          if (el.scrollTop + el.clientHeight + 4 < el.scrollHeight) pause(true);
        }}
      >
        {result.text || (result.done ? "Empty stream" : "Waiting for output…")}
      </pre>
    </section>
  );
}

function Output({ f, route, act }) {
  const [value, setValue] = useState(null);
  const args = { id: route.id, step: f.step, file: f.name };
  const [open, setOpen] = useState(false);
  const [url, setUrl] = useState(null);
  const ext = f.name.split(".").at(-1).toLowerCase();
  const mime = {
    png: "image/png",
    jpg: "image/jpeg",
    jpeg: "image/jpeg",
    webp: "image/webp",
  }[ext];
  const image = typeof mime === "string" && f.bytes <= 16777216;
  useEffect(() => {
    if (!open || !image) return;
    let stopped = false,
      objectUrl;
    api(
      { scope: route.scope },
      { op: "download", id: route.id, step: f.step, file: f.name },
      true,
    )
      .then((blob) => {
        if (stopped) return;
        objectUrl = URL.createObjectURL(blob.slice(0, blob.size, mime));
        setUrl(objectUrl);
      })
      .catch((e) => {
        if (!stopped) setValue(e.message);
      });
    return () => {
      stopped = true;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [open, image, route.scope, route.id, f.step, f.name, mime]);
  async function toggle(e) {
    if (image) {
      setUrl(null);
      setOpen(e.currentTarget.open);
      return;
    }
    if (!e.currentTarget.open || value !== null) return;
    try {
      const text = await api(route, { op: "output", ...args });
      setValue(
        /[\u0000\ufffd]/.test(text) ? "Binary file" : text || "Empty file",
      );
    } catch (e) {
      setValue(e.message);
    }
  }
  return (
    <details onToggle={toggle}>
      <summary>
        {route.step ? "" : f.step + " / "}
        {f.name.replace(/^artifacts\//, "")}
      </summary>
      <section>
        <div className="row">
          <button
            onClick={() =>
              act(() =>
                download(
                  route,
                  { op: "download", ...args },
                  f.name.split("/").pop(),
                ),
              )
            }
          >
            Download
          </button>
          <small>{fmt(f.bytes)} bytes</small>
          {f.discarded > 0 && (
            <small>{fmt(f.discarded)} earlier bytes discarded</small>
          )}
          <code>{f.hash}</code>
        </div>
        {url ? (
          <img
            className="evidence-image"
            src={url}
            alt={f.name}
            onError={() => {
              setUrl(null);
              setValue("Unable to display image");
            }}
          />
        ) : (
          <pre>{value ?? "Loading…"}</pre>
        )}
      </section>
    </details>
  );
}
function Outputs({ route, data, act }) {
  if (!data.files.total) return null;
  return (
    <section>
      <h2>{route.step ? "Files and logs" : "Outputs"}</h2>
      {data.files.rows.map((f) => (
        <Output
          key={[f.step, f.name, f.hash].join("/")}
          f={f}
          route={route}
          act={act}
        />
      ))}
      <Pager route={route} field="files" data={data.files} name="Outputs" />
    </section>
  );
}
function Text({ name, children }) {
  return (
    <section>
      <h2>{name}</h2>
      <pre>{children}</pre>
    </section>
  );
}
function Step({ route, data, act }) {
  const { definition: s, result: o } = data.steps.rows[0];
  const [op, env] = operation(s);
  const est = o?.session?.api_estimate;
  return (
    <>
      <Fields
        items={[
          ["Operation", op],
          ["Environment", env],
          ["State", o && <State value={o.state} />],
          [
            "Duration",
            o && (
              <Duration
                value={o.elapsed_ms}
                state={o.state}
                at={data.received}
              />
            ),
          ],
          ["Exit code", o?.exit],
          [
            "Timeout",
            s.command.length || s.agent
              ? s.timeout == null
                ? "None"
                : fmt(s.timeout) + " s"
              : null,
          ],
          ["Log limit", s.log_bytes && fmt(s.log_bytes) + " bytes per stream"],
          ["Resource", s.resource],
        ]}
      />
      {o &&
        ["running", "queued"].includes(o.state) &&
        (s.agent || s.command.length > 0) && (
          <LiveOutput
            key={[route.scope, route.id, s.id].join("/")}
            id={route.id}
            scope={route.scope}
            step={s.id}
            worker={!!s.agent}
          />
        )}
      {s.command.length > 0 && (
        <>
          <Text name="Command">
            {s.command
              .map((a) =>
                /^[\w./:=+-]+$/.test(a)
                  ? a
                  : "'" + a.replaceAll("'", "'\\''") + "'",
              )
              .join(" ")}
          </Text>
          {s.image && <Text name="Image">{s.image}</Text>}
        </>
      )}
      {s.agent && (
        <>
          <Text name="Assignment">{s.agent.prompt}</Text>
          <Fields
            items={[
              ["Access", s.agent.write ? "Can edit" : "Read only"],
              ["Requested model", s.agent.model],
              ["Reported model", o?.session?.reported_models?.join(", ")],
              ["Tokens", o && fmt(o.usage?.total)],
              ["Input", o && fmt(o.usage?.input)],
              ["Cached input", o && fmt(o.usage?.cached)],
              ["Output", o && fmt(o.usage?.output)],
              ["API estimate", o && money(est?.usd)],
              ["Pricing model", est && est.model + " · " + est.source],
              ["Rate table", est?.rates],
              ["Reported cost", o && money(o.session?.reported_usd)],
            ]}
          />
        </>
      )}
      {s.question && (
        <section>
          <h2>Question</h2>
          <p>{s.question}</p>
        </section>
      )}
      {s.needs.length > 0 && (
        <section>
          <h2>Depends on</h2>
          <div className="row">
            {s.needs.map((id) => (
              <StepLink route={route} key={id} id={id} />
            ))}
          </div>
        </section>
      )}
      {(s.inputs != null || s.workspace_from || s.event || s.saved) && (
        <Text name="Inputs">
          {JSON.stringify(
            {
              files: s.inputs,
              workspace_from: s.workspace_from,
              event: s.event,
              saved: s.saved,
            },
            null,
            2,
          )}
        </Text>
      )}
      {s.outputs.length > 0 && (
        <Text name="Declared outputs">{s.outputs.join("\n")}</Text>
      )}
      {o?.note && o.note !== s.question && (
        <section>
          <h2>Result</h2>
          <p>{o.note}</p>
        </section>
      )}
      <Outputs data={data} route={route} act={act} />
      <details>
        <summary>Step definition</summary>
        <pre>{JSON.stringify(s, null, 2)}</pre>
      </details>
    </>
  );
}
function Review({ data, route, draft, setDraft, act, confirm, busy }) {
  const { run, question } = data;
  const q = draft?.question ?? question;
  if (!q) return null;
  const changed = !!draft && draft.revision !== run.revision;
  async function decide(label, decision) {
    if (
      decision !== "hold" &&
      !(await confirm(
        label +
          " this run?" +
          (decision === "approve" ? " Remaining steps can run." : ""),
        label,
      ))
    )
      return;
    await api(route, {
      op: "answer",
      id: run.id,
      step: q.id,
      reason: draft.text,
      decision,
      revision: draft.revision,
    });
    setDraft(null);
  }
  return (
    <section className="panel">
      <div className="row">
        <small>Review</small>
        <StepLink route={route} id={q.id} />
      </div>
      <h2>{q.question}</h2>
      {run.review_source?.warning && (
        <div className="notice" role="status">
          {run.review_source.warning}
        </div>
      )}
      {changed && (
        <div className="notice">
          This review changed. Your draft is still here.{" "}
          <button
            onClick={() =>
              setDraft(
                question?.id === q.id
                  ? { ...draft, revision: run.revision }
                  : null,
              )
            }
          >
            {question?.id === q.id ? "Use latest review" : "Dismiss draft"}
          </button>
        </div>
      )}
      <textarea
        value={draft?.text ?? ""}
        disabled={busy}
        onChange={(e) =>
          setDraft(
            e.target.value
              ? {
                  text: e.target.value,
                  revision: draft?.revision ?? run.revision,
                  question: q,
                }
              : null,
          )
        }
        placeholder="Reason for this decision"
        aria-label="Reason for this decision"
        maxLength={8192}
      />
      <div className="row">
        {[
          ["Approve", "approve"],
          ["Hold", "hold"],
          ["Request changes", "changes_requested"],
          ["Decline", "decline"],
        ].map(([label, key]) => (
          <button
            key={key}
            className={key === "approve" ? "primary" : ""}
            disabled={busy || !draft?.text.trim() || changed}
            onClick={() => act(() => decide(label, key))}
          >
            {label}
          </button>
        ))}
      </div>
    </section>
  );
}
export function Actions({ route, data, act, confirm, busy, setDraft }) {
  if (!data?.row || route.step) return null;
  const { row: r, run } = data;
  if (run) {
    const active = ["running", "queued"].includes(run.state);
    return (
      <>
        {!active && (
          <button
            disabled={busy}
            onClick={() =>
              act(() =>
                download(
                  route,
                  { op: "report", id: r.id },
                  "run-" + r.id.slice(0, 8) + ".html",
                ),
              )
            }
          >
            Export summary
          </button>
        )}
        {(active || run.state === "waiting") && (
          <button
            disabled={busy}
            onClick={() =>
              act(async () => {
                if (await confirm("Stop this run?", "Stop")) {
                  await api(route, { op: "stop", id: r.id });
                  setDraft(null);
                }
              })
            }
          >
            Stop
          </button>
        )}
      </>
    );
  }
  if (r.source !== "registered") return null;
  const label = r.paused ? "Resume" : "Pause";
  return (
    <button
      disabled={busy}
      onClick={() =>
        act(async () => {
          if (await confirm(label + " dispatches for " + r.name + "?", label))
            await api(route, { op: "pause", name: r.name, paused: !r.paused });
        })
      }
    >
      {label}
    </button>
  );
}
function Run(props) {
  const { route, data, act } = props;
  const { row: r, run, related } = data;
  const usage = run.usage;
  const value = (usd, n) =>
    money(usd) + (n && n < usage.attempts ? " · partial" : "");
  return (
    <>
      <Fields
        items={[
          ["Project", project(r)],
          ["State", <State value={run.state} />],
          ["Started", <Stamp at={run.created_ms} />],
          [
            "Duration",
            <Duration
              value={run.elapsed_ms}
              state={run.state}
              at={data.received}
            />,
          ],
          ...(usage.attempts
            ? [
                ["Tokens", fmt(usage.tokens)],
                [
                  "API estimate",
                  value(usage.api_estimate_usd, usage.estimated),
                ],
                ["Reported cost", value(usage.reported_usd, usage.priced)],
              ]
            : []),
        ]}
      />
      <Review {...props} />
      {(related.length > 0 || r.streams.length > 0) && (
        <div className="row">
          {related.length > 0 && <small>Recipe</small>}
          {related.map((t) => (
            <RecipeLink route={route} r={t} key={t.name + t.source + t.hash}>
              {t.name}
              {t.revision ? " · v" + t.revision : ""}
            </RecipeLink>
          ))}
          {r.streams.length > 0 && <small>Workstream</small>}
          {r.streams.map((id) => (
            <a
              key={id}
              href={href(route, "streams", { id, scope: route.scope })}
            >
              {id}
            </a>
          ))}
        </div>
      )}
      <Steps route={route} data={data} />
      <Outputs route={route} data={data} act={act} />
      {run.decisions.length > 0 && (
        <section>
          <h2>Decisions</h2>
          {run.decisions.map((d, i) => (
            <section key={i} className="panel">
              <div className="row">
                <StepLink route={route} id={d.step} />
                {cap(d.verdict)} <small>{d.actor}</small>
                <Stamp at={d.at_ms} />
              </div>
              <p>{d.reason}</p>
            </section>
          ))}
        </section>
      )}
      <details>
        <summary>Source and identifiers</summary>
        <section>
          {[
            ["Source", run.source],
            ["Snapshot", run.snapshot],
            ["Run", run.id],
            ["Recipe", run.recipe_hash || run.resolvedHash],
            ["Event", run.event_hash],
          ]
            .filter(([, v]) => v)
            .map(([k, v]) => (
              <section key={k}>
                <small>{k}</small>
                <code>{v}</code>
              </section>
            ))}
          {run.parent && (
            <RunLink route={route} r={{ ...r, id: run.parent }}>
              Previous run
            </RunLink>
          )}
        </section>
      </details>
    </>
  );
}
function Recipe({ data, route, act }) {
  const { row: r, origin, related, list, at } = data;
  const command =
    "flowfield " +
    (r.project ? "--project " + r.project + " " : "") +
    (r.reference ? "plan " + r.reference : "show " + r.origin);
  return (
    <>
      <Fields
        items={[
          ["Project", project(r)],
          ["Recipe", r.name],
          ["Source", src(r)],
          ["Revision", r.revision],
          [
            "Schedule",
            r.every
              ? "Every " + fmt(r.every) + " s · " + fmt(r.remaining) + " left"
              : null,
          ],
          ["Dispatch", r.origin ? (r.paused ? "Paused" : "Enabled") : null],
          ["Execution", access(r)],
        ]}
      />
      {r.description && <p>{r.description}</p>}
      {origin && (
        <section>
          <h2>Registered from</h2>
          <RunLink route={route} r={origin}>
            {origin.title + " · " + origin.id.slice(0, 8)}
          </RunLink>
          <small>Snapshot</small>
          <code>{r.snapshot}</code>
        </section>
      )}
      <Steps route={route} data={data} />
      <section>
        <div className="pair">
          <h2>Inspect in terminal</h2>
          <button
            onClick={() => act(() => navigator.clipboard.writeText(command))}
          >
            Copy
          </button>
        </div>
        <pre>{command}</pre>
      </section>
      {r.revision && related.length > 1 && (
        <div className="row">
          <small>Revisions</small>
          {related.map((t) => (
            <RecipeLink key={t.hash} route={route} r={t}>
              v{t.revision}
            </RecipeLink>
          ))}
        </div>
      )}
      {list.total > 0 && (
        <section>
          <h2>Matching runs</h2>
          <Runs route={route} list={list} at={at} />
        </section>
      )}
    </>
  );
}
export function Detail(props) {
  const { route, data } = props;
  if (route.step) return <Step {...props} />;
  if (route.view === "runs") return <Run {...props} />;
  if (route.view === "recipes") return <Recipe {...props} />;
  return (
    <>
      <Runs route={route} list={data.list} at={data.at} />
      <Usage route={route} list={data.usage} at={data.at} />
    </>
  );
}
