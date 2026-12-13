"use strict";
history.scrollRestoration = "manual";
const $ = (id) => document.getElementById(id);
function el(tag, cls, ...children) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  n.append(...children.filter((c) => c !== null && c !== undefined));
  return n;
}
const row = (...c) => el("div", "row", ...c),
  stack = (...c) => el("div", "stack", ...c),
  title = (t) => el("h2", null, t),
  small = (t) => el("small", null, t),
  mono = (t) => el("code", null, t),
  block = (t) => el("pre", null, t),
  summary = (t) => el("summary", null, t),
  panel = (...c) => el("section", "panel", ...c);
const empty = (t) => el("p", "empty", t);
const fmt = (n) => (n == null ? "—" : Number(n).toLocaleString());
const time = (n) =>
  n == null
    ? "—"
    : n < 1000
      ? n + " ms"
      : n < 60000
        ? (n / 1000).toFixed(1) + " s"
        : n >= 3600000
          ? Math.floor(n / 3600000) +
            "h " +
            Math.floor((n % 3600000) / 60000) +
            "m"
          : Math.floor(n / 60000) + "m " + Math.floor((n % 60000) / 1000) + "s";
const date = (t) => {
  let d = new Date(t),
    n = el(
      "time",
      null,
      d.toLocaleString(undefined, {
        month: "short",
        day: "numeric",
        hour: "numeric",
        minute: "2-digit",
      }),
    );
  n.dateTime = d.toISOString();
  n.title = d.toString();
  return n;
};
const cap = (t) => t.charAt(0).toUpperCase() + t.slice(1).replaceAll("_", " ");
const state = (t) => el("span", "state", el("span", "dot " + t), cap(t));
const cell = (t, d) => el("div", null, t, d ? small(d) : null);
const fields = (items, cls) =>
  el(
    "dl",
    cls,
    ...items
      .filter(([, v]) => v != null)
      .map(([k, v]) => el("div", null, el("dt", null, k), el("dd", null, v))),
  );
const btn = (t, fn, cls) => {
  let b = el("button", cls, t);
  b.type = "button";
  b.onclick = () => busy(b, fn);
  return b;
};
async function busy(b, fn) {
  b.disabled = true;
  try {
    await fn();
  } catch (e) {
    problem(e);
  } finally {
    b.disabled = false;
  }
}
function table(headers, rows) {
  if (!rows.length) return empty("No matches");
  let body = el("tbody");
  for (const cells of rows) {
    const tr = el("tr");
    for (const [i, c] of cells.entries()) {
      let td = el("td", null, c ?? "—");
      td.dataset.label = headers[i];
      tr.append(td);
    }
    const a = tr.querySelector("a");
    if (a)
      tr.onclick = (e) => {
        if (!e.target.closest("a,button") && !getSelection().toString())
          a.click();
      };
    body.append(tr);
  }
  return el(
    "div",
    "grid",
    el(
      "table",
      null,
      el(
        "thead",
        null,
        el("tr", null, ...headers.map((t) => el("th", null, t))),
      ),
      body,
    ),
  );
}
const views = {
  inbox: "Inbox",
  runs: "Runs",
  recipes: "Recipes",
  streams: "Workstreams",
  usage: "Usage",
};
const icons = {
  inbox: "M3 13 7 4h10l4 9v6H3zM3 13h5l2 3h4l2-3h5",
  runs: "M3 12a9 9 0 1 1 18 0 9 9 0 1 1-18 0M10 8l6 4-6 4z",
  recipes: "M5 4h14v16H5zM9 8h6M9 12h6M9 16h3",
  streams:
    "M6 3v13a4 4 0 1 0 4 4M18 3v3c0 6-12 3-12 10M4 3a2 2 0 1 0 4 0 2 2 0 1 0-4 0M16 3a2 2 0 1 0 4 0 2 2 0 1 0-4 0",
  usage: "M4 20h16M6 16V9m6 7V4m6 12v-5",
};
function icon(k) {
  const ns = "http://www.w3.org/2000/svg",
    svg = document.createElementNS(ns, "svg"),
    p = document.createElementNS(ns, "path");
  for (const [a, b] of Object.entries({
    viewBox: "0 0 24 24",
    width: 17,
    height: 17,
    fill: "none",
    stroke: "currentColor",
    "stroke-linejoin": "round",
    "stroke-linecap": "round",
    "stroke-width": 1.7,
    "aria-hidden": true,
  }))
    svg.setAttribute(a, b);
  p.setAttribute("d", icons[k]);
  svg.append(p);
  return svg;
}
let cred = sessionStorage.getItem("session"),
  data,
  route,
  version = 0,
  shown = "",
  dirty = false,
  editing = false;
const positions = new Map();
const read = () =>
  Object.fromEntries(new URLSearchParams(location.hash.slice(1)));
const href = (view, args = {}) =>
  "#" + new URLSearchParams({ view, project: route?.project ?? "*", ...args });
function link(t, view, args) {
  let a = el("a", null, t);
  a.href = href(view, args);
  return a;
}
const project = (r) => r.project ?? "";
const projectName = (r) => r.project || "Default";
const runLink = (r, t = r.title) =>
  link(t, "runs", { id: r.id, scope: project(r) });
const key = (r) => [r.source, r.name, r.hash].join(":");
const recipeLink = (r, t = r.title) =>
  link(t, "recipes", { id: key(r), scope: project(r) });
function problem(e, retry = false) {
  $("problem").replaceChildren(
    e.message || "Request failed",
    btn(retry ? "Retry" : "Dismiss", () => {
      $("problem").replaceChildren();
      if (retry) return refresh();
    }),
  );
}
async function post(path, body, raw = false) {
  const r = await fetch(path, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      ...(cred ? { Authorization: "Bearer " + cred } : {}),
    },
    body: JSON.stringify(body),
    signal: AbortSignal.timeout(20000),
  });
  if (!r.ok)
    throw Error(
      (await r.json().catch(() => ({}))).error ||
        "Request failed (" + r.status + ")",
    );
  return raw ? r.blob() : r.json();
}
const api = (action, scope = route?.scope, raw = false) =>
  post("/api", { project: scope || null, action }, raw);
async function download(action, name) {
  const blob = await api(action, route.scope, true);
  const a = el("a");
  a.download = name;
  a.href = URL.createObjectURL(blob);
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 5000);
}
function confirmAction(t, label) {
  const d = $("confirm");
  $("prompt").textContent = t;
  $("accept").textContent = label;
  d.returnValue = "cancel";
  return new Promise((resolve) => {
    d.onclose = () => resolve(d.returnValue === "ok");
    d.showModal();
  });
}
const scoped = (rows) =>
  rows.filter((r) => route.project === "*" || project(r) === route.project);
function shell(runs) {
  const p = $("project");
  const options = [
    ["*", "All projects"],
    ["", "Default"],
    ...data.names.map((n) => [n, n]),
  ];
  if (
    [...p.options].map((o) => o.value).join() !==
    options.map((o) => o[0]).join()
  ) {
    p.replaceChildren(...options.map(([id, name]) => new Option(name, id)));
  }
  p.value = route.project;
  $("home").href = href("runs");
  const count = runs.filter((r) => r.state === "waiting").length;
  const items = Object.entries(views).map(([k, t]) => {
    const a = link(t, k);
    a.prepend(icon(k));
    if (k === route.view) a.setAttribute("aria-current", "page");
    if (k === "inbox" && count) a.append(el("span", "count", count));
    return a;
  });
  if (
    $("nav").textContent !== items.map((i) => i.textContent).join("") ||
    !$("nav").querySelector("[aria-current]")?.href.endsWith(href(route.view))
  )
    $("nav").replaceChildren(...items);
  const recent = runs.slice(0, 5).map((r) => {
    const a = runLink(r, el("span", null, r.title));
    a.prepend(el("span", "dot " + r.state));
    a.title = r.title + " · " + projectName(r);
    return a;
  });
  if (!$("recent").contains(document.activeElement))
    $("recent").replaceChildren(
      ...(recent.length ? [small("Recent runs"), ...recent] : []),
    );
}
function heading(name, actions = [], parent) {
  const parts = [];
  if (route.id) parts.push(link(views[route.view], route.view), small("/"));
  if (parent) parts.push(parent, small("/"));
  const h = el("h1", null, name);
  h.title = name;
  parts.push(h);
  $("crumbs").replaceChildren(...parts);
  $("actions").replaceChildren(...actions);
  document.title = name + " · Flowfield";
}
function filters() {
  const v = route.view;
  $("filters").hidden = !!route.id || v === "usage";
  if ($("filters").hidden) return;
  $("search").value = route.q || "";
  $("search").placeholder = "Search " + views[v].toLowerCase();
  const entries =
    v === "recipes"
      ? [
          ["", "Current"],
          ["store", "Saved"],
          ["workflow", "Registered"],
          ["example", "Examples"],
          ["history", "All revisions"],
        ]
      : v === "runs"
        ? [
            ["", "All states"],
            ...[
              "running",
              "queued",
              "waiting",
              "passed",
              "failed",
              "interrupted",
              "declined",
              "stopped",
            ].map((n) => [n, cap(n)]),
          ]
        : [];
  $("filter").hidden = !entries.length;
  $("filter").replaceChildren(...entries.map(([v, t]) => new Option(t, v)));
  $("filter").value = route.filter || "";
}
const matches = (...values) =>
  (route.q || "")
    .toLowerCase()
    .trim()
    .split(/\s+/)
    .every((word) => values.flat().join(" ").toLowerCase().includes(word));
function runsTable(rows, inbox = false) {
  return table(
    ["Run", inbox ? "Question" : "State", "Steps", "Duration", "Started"],
    rows.map((r) => [
      cell(runLink(r), projectName(r) + " · " + r.id.slice(0, 8)),
      inbox ? r.questions.join(" ") : state(r.state),
      r.passed + " / " + r.steps,
      time(r.elapsed),
      date(r.created),
    ]),
  );
}
const source = (r) =>
  ({ store: "Saved", workflow: "Registered", example: "Example" })[r.source];
const access = (r) =>
  [
    r.host && "Host",
    r.agents && "Agent",
    r.steps.some((s) => s.image) && "Docker",
  ]
    .filter(Boolean)
    .join(", ") || "—";
function index(runs) {
  const v = route.view;
  heading(views[v]);
  if (v === "recipes") {
    const items = scoped(data.recipes).filter(
      (r) =>
        (!route.filter ||
          route.filter === "history" ||
          r.source === route.filter) &&
        (route.filter === "history" || r.current !== false) &&
        matches(
          r.name,
          r.title,
          r.description,
          r.tags,
          r.steps.map((s) => s.id),
          projectName(r),
        ),
    );
    if (!items.length && !route.q && !route.filter)
      return stack(
        title("No saved recipes"),
        block(
          "flowfield " +
            (route.project && route.project !== "*"
              ? "--project " + route.project + " "
              : "") +
            "save NAME FILE",
        ),
      );
    return table(
      ["Recipe", "Project", "Source", "Steps", "Execution"],
      items.map((r) => [
        cell(recipeLink(r), r.name + (r.revision ? " · v" + r.revision : "")),
        projectName(r),
        source(r) + (r.paused ? " · paused" : ""),
        r.steps.length,
        access(r),
      ]),
    );
  }
  if (v === "streams") {
    const groups = new Map();
    for (const r of runs)
      for (const n of r.streams) {
        const k = project(r) + ":" + n;
        if (!groups.has(k)) groups.set(k, { n, r, items: [] });
        groups.get(k).items.push(r);
      }
    if (!groups.size)
      return stack(
        title("No workstreams"),
        block("flowfield stream NAME RUN_ID …"),
      );
    return table(
      ["Workstream", "Project", "Runs", "Waiting", "Latest run"],
      [...groups.values()]
        .filter(({ n, r, items }) =>
          matches(
            n,
            projectName(r),
            items.map((t) => t.title),
          ),
        )
        .map(({ n, r, items }) => [
          link(n, v, { id: n, scope: project(r) }),
          projectName(r),
          items.length,
          items.filter((t) => t.state === "waiting").length,
          state(r.state),
        ]),
    );
  }
  if (v === "usage") return usage(runs);
  const inbox = v === "inbox";
  const list = runs.filter(
    (r) =>
      (inbox
        ? r.state === "waiting"
        : !route.filter || r.state === route.filter) &&
      matches(r.title, r.id, projectName(r), r.questions, r.streams, r.failed),
  );
  if (!runs.length && !inbox)
    return stack(
      title("No runs yet"),
      el("p", null, "Ask your coding agent to run work in Flowfield."),
      link("Browse recipes", "recipes"),
    );
  if (!list.length && inbox && !route.q) return empty("No pending reviews");
  return runsTable(list, inbox);
}
function usage(runs) {
  const attempts = runs.flatMap((r) => r.attempts.map((a) => ({ ...a, r })));
  const measured = attempts.filter((a) => a.usage?.total != null);
  const priced = attempts.filter((a) => a.session.reported_usd != null);
  const stats = fields(
    [
      ["Runs", runs.length],
      ["Waiting for review", runs.filter((r) => r.state === "waiting").length],
      ["Worker attempts", attempts.length],
      [
        "Measured tokens",
        measured.length
          ? fmt(measured.reduce((s, a) => s + a.usage.total, 0))
          : "—",
      ],
      [
        "Reported cost",
        priced.length
          ? "$" +
            priced.reduce((s, a) => s + a.session.reported_usd, 0).toFixed(3)
          : "—",
      ],
    ],
    "stats",
  );
  if (!attempts.length) return stack(stats, empty("No worker attempts"));
  return stack(
    stats,
    small(
      measured.length +
        " of " +
        attempts.length +
        " attempts reported tokens · " +
        priced.length +
        " reported cost",
    ),
    table(
      ["Run", "Harness", "Requested model", "Reported model", "Tokens", "Time"],
      attempts.map((a) => [
        cell(runLink(a.r), a.worker),
        a.session.harness,
        a.session.requested_model,
        a.session.reported_models?.join(", "),
        fmt(a.usage?.total),
        time(a.elapsed),
      ]),
    ),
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
const stepLink = (id) =>
  link(id, route.view, { id: route.id, scope: route.scope, step: id });
function steps(plan, run) {
  return stack(
    title("Steps"),
    table(
      [
        "Step",
        "Operation",
        "Environment",
        ...(run ? ["State", "Duration"] : ["Depends on", "Outputs"]),
      ],
      plan.steps.map((s, i) => {
        const o = run?.steps[i];
        return [
          stepLink(s.id),
          ...operation(s),
          ...(o
            ? [state(o.state), time(o.elapsed_ms)]
            : [s.needs.join(", ") || "—", s.outputs.length || "—"]),
        ];
      }),
    ),
  );
}
function fileList(run, selected, all = false) {
  const results = [];
  for (const s of run.steps) {
    if (selected && selected !== s.id) continue;
    for (const [file, f] of Object.entries(s.evidence || {})) {
      if (!all && !file.startsWith("artifacts/")) continue;
      const args = { id: run.id, step: s.id, file };
      const filename = file.split("/").pop();
      const d = el("details");
      const output = block("Loading…");
      const tools = row(
        btn("Download", () => download({ op: "download", ...args }, filename)),
        small(fmt(f.bytes) + " bytes"),
        mono(f.hash),
      );
      d.append(
        summary(
          (selected ? "" : s.id + " / ") + file.replace(/^artifacts\//, ""),
        ),
        stack(tools, output),
      );
      d.ontoggle = async () => {
        if (!d.open) return;
        try {
          let text = await api({ op: "output", ...args });
          output.textContent = /[\u0000\ufffd]/.test(text)
            ? "Binary file"
            : text || "Empty file";
        } catch (e) {
          output.textContent = e.message;
        }
      };
      results.push(d);
    }
  }
  return results.length
    ? stack(title(all ? "Files and logs" : "Outputs"), ...results)
    : null;
}
function stepPage(plan, run, parent) {
  const s = plan.steps.find((t) => t.id === route.step),
    o = run?.steps.find((t) => t.id === route.step);
  if (!s) throw Error("Step missing");
  heading(s.id, [], parent);
  const [op, env] = operation(s);
  const items = [
    fields([
      ["Operation", op],
      ["Environment", env],
      ["State", o && state(o.state)],
      ["Duration", o && time(o.elapsed_ms)],
      ["Exit code", o?.exit],
      ["Timeout", s.command.length || s.agent ? s.timeout_s + " s" : null],
      ["Resource", s.resource],
    ]),
  ];
  if (s.command.length) {
    const quoted = s.command
      .map((a) =>
        /^[\w./:=+-]+$/.test(a) ? a : "'" + a.replaceAll("'", "'\\''") + "'",
      )
      .join(" ");
    items.push(stack(title("Command"), block(quoted)));
    if (s.image) items.push(stack(title("Image"), mono(s.image)));
  }
  if (s.agent)
    items.push(
      stack(
        title("Assignment"),
        block(s.agent.prompt),
        fields([
          ["Access", s.agent.write ? "Can edit" : "Read only"],
          ["Requested model", s.agent.model],
          ["Reported model", o?.session?.reported_models?.join(", ")],
          ["Tokens", o?.usage?.total != null ? fmt(o.usage.total) : null],
        ]),
      ),
    );
  if (s.question)
    items.push(stack(title("Question"), el("p", null, s.question)));
  if (s.needs.length)
    items.push(stack(title("Depends on"), row(...s.needs.map(stepLink))));
  if (s.inputs != null || s.workspace_from || s.event || s.saved)
    items.push(
      stack(
        title("Inputs"),
        block(
          JSON.stringify(
            {
              files: s.inputs,
              workspace_from: s.workspace_from,
              event: s.event,
              saved: s.saved,
            },
            null,
            2,
          ),
        ),
      ),
    );
  if (s.outputs.length)
    items.push(stack(title("Declared outputs"), block(s.outputs.join("\n"))));
  if (o && o.note && o.note !== s.question)
    items.push(stack(title("Result"), el("p", null, o.note)));
  if (run) items.push(fileList(run, s.id, true));
  items.push(
    el(
      "details",
      null,
      summary("Step definition"),
      block(JSON.stringify(s, null, 2)),
    ),
  );
  return items;
}
function review(run) {
  const step = run.steps.find((s) => s.state === "waiting");
  if (!step) return null;
  const input = el("textarea");
  input.maxLength = 8192;
  input.placeholder = "Reason for this decision";
  input.setAttribute("aria-label", input.placeholder);
  input.oninput = () => {
    dirty = !!input.value;
    input.setCustomValidity("");
  };
  const action = (name, decision) =>
    btn(
      name,
      async () => {
        if (!input.value.trim()) {
          input.setCustomValidity("Enter a reason");
          input.reportValidity();
          return;
        }
        if (
          decision !== "hold" &&
          !(await confirmAction(
            name +
              " this run?" +
              (decision === "approve" ? " Remaining steps can run." : ""),
            name,
          ))
        )
          return;
        await api({
          op: "answer",
          id: run.id,
          step: step.id,
          reason: input.value,
          decision,
          revision: run.revision,
        });
        dirty = false;
        await refresh(true);
      },
      decision === "approve" ? "primary" : "",
    );
  return panel(
    row(small("Review"), stepLink(step.id)),
    title(step.question),
    input,
    row(
      action("Approve", "approve"),
      action("Hold", "hold"),
      action("Request changes", "changes_requested"),
      action("Decline", "decline"),
    ),
  );
}
function runPage(run, r) {
  if (route.step) return stepPage(run.plan, run, runLink(r));
  const active = ["running", "queued"].includes(run.state);
  const actions = [];
  if (!active)
    actions.push(
      btn("Export summary", () =>
        download(
          { op: "report", id: r.id },
          "run-" + r.id.slice(0, 8) + ".html",
        ),
      ),
    );
  if (active || run.state === "waiting")
    actions.push(
      btn("Stop", async () => {
        if (await confirmAction("Stop this run?", "Stop")) {
          await api({ op: "stop", id: r.id });
          dirty = false;
          await refresh(true);
        }
      }),
    );
  heading(r.title, actions);
  const items = [
    fields([
      ["Project", projectName(r)],
      ["State", state(run.state)],
      ["Started", date(run.created_ms)],
      ["Duration", time(run.elapsed_ms)],
      ["Tokens", run.usage.attempts ? fmt(run.usage.tokens) : null],
    ]),
  ];
  if (run.state === "waiting") items.push(review(run));
  const recipes = data.recipes.filter(
    (t) =>
      t.project === r.project &&
      (t.hash === r.resolvedHash || t.hash === r.recipeHash),
  );
  if (recipes.length || r.streams.length)
    items.push(
      row(
        ...(recipes.length ? [small("Recipe")] : []),
        ...recipes.map((t) =>
          recipeLink(t, t.name + (t.revision ? " · v" + t.revision : "")),
        ),
        ...(r.streams.length ? [small("Workstream")] : []),
        ...r.streams.map((n) =>
          link(n, "streams", { id: n, scope: project(r) }),
        ),
      ),
    );
  items.push(steps(run.plan, run), fileList(run));
  if (run.decisions.length)
    items.push(
      stack(
        title("Decisions"),
        ...run.decisions.map((d) =>
          panel(
            row(
              stepLink(d.step),
              cap(d.verdict),
              small(d.actor),
              date(d.at_ms),
            ),
            el("p", null, d.reason),
          ),
        ),
      ),
    );
  const parent =
    run.parent &&
    data.runs.find((t) => t.id === run.parent && project(t) === project(r));
  items.push(
    el(
      "details",
      null,
      summary("Source and identifiers"),
      stack(
        ...[
          ["Source", run.source],
          ["Snapshot", run.snapshot],
          ["Run", run.id],
          ["Recipe", run.recipe_hash || run.resolvedHash],
          ["Event", run.event_hash],
        ]
          .filter(([, v]) => v)
          .map(([k, v]) => stack(small(k), mono(v))),
        parent ? runLink(parent, "Previous run") : null,
      ),
    ),
  );
  return items;
}
function recipePage(recipe, plan, runs) {
  if (route.step) return stepPage(plan, null, recipeLink(recipe));
  const actions = [];
  if (recipe.source === "workflow") {
    const label = recipe.paused ? "Resume" : "Pause";
    actions.push(
      btn(label, async () => {
        if (
          await confirmAction(
            label + " dispatches for " + recipe.name + "?",
            label,
          )
        ) {
          await api({ op: "pause", name: recipe.name, paused: !recipe.paused });
          await refresh(true);
        }
      }),
    );
  }
  heading(recipe.title, actions);
  const origin = runs.find((r) => r.id === recipe.origin);
  const items = [
    fields([
      ["Project", projectName(recipe)],
      ["Recipe", recipe.name],
      ["Source", source(recipe)],
      ["Revision", recipe.revision],
      [
        "Dispatch",
        recipe.origin ? (recipe.paused ? "Paused" : "Enabled") : null,
      ],
      ["Execution", access(recipe)],
    ]),
    plan.description ? el("p", null, plan.description) : null,
  ];
  if (origin)
    items.push(
      stack(
        title("Registered from"),
        runLink(origin, origin.title + " · " + origin.id.slice(0, 8)),
        small("Snapshot"),
        mono(recipe.snapshot),
      ),
    );
  items.push(steps(plan));
  const cmd =
    "flowfield " + (recipe.project ? "--project " + recipe.project + " " : "");
  const text = recipe.reference
    ? cmd + "plan " + recipe.reference
    : cmd + "show " + recipe.origin;
  items.push(
    stack(
      el(
        "div",
        "pair",
        title("Inspect in terminal"),
        btn("Copy", () => navigator.clipboard.writeText(text)),
      ),
      block(text),
    ),
  );
  if (recipe.revision) {
    const versions = data.recipes.filter(
      (r) =>
        r.project === recipe.project &&
        r.source === "store" &&
        r.name === recipe.name,
    );
    if (versions.length > 1)
      items.push(
        row(
          small("Revisions"),
          ...versions.map((t) => recipeLink(t, "v" + t.revision)),
        ),
      );
  }
  const related = runs.filter(
    (t) => recipe.hash === t.recipeHash || recipe.hash === t.resolvedHash,
  );
  if (related.length)
    items.push(stack(title("Matching runs"), runsTable(related)));
  return items;
}
async function refresh(force = false) {
  const token = ++version;
  if (!cred) {
    $("status").textContent = "Sign in required";
    $("content").replaceChildren(
      stack(
        title("Open the dashboard"),
        el("p", null, "Run this command and open the private link it prints."),
        block("flowfield dashboard"),
      ),
    );
    return;
  }
  try {
    const next = await api({ op: "overview" }, "");
    if (token !== version) return;
    const runs = scoped(next.runs),
      id = route.id,
      view = route.view,
      rows = runs.filter((r) => project(r) === route.scope);
    const r = id && rows.find((r) => r.id === id);
    const rec =
      id &&
      next.recipes.find((t) => key(t) === id && project(t) === route.scope);
    let detail = null;
    if (id && view === "runs" && r) detail = await api({ op: "detail", id });
    if (id && view === "recipes" && rec)
      detail = rec.origin
        ? (await api({ op: "detail", id: rec.origin })).plan
        : await api({ op: "plan", reference: rec.reference });
    if (token !== version) return;
    const sig = JSON.stringify([
      route,
      ...(id && view === "runs"
        ? [
            r?.state,
            detail?.revision,
            Math.floor((detail?.elapsed_ms || 0) / 1000),
            r?.streams,
            next.recipes.length,
          ]
        : [runs, next.recipes]),
    ]);
    data = next;
    $("status").textContent = "Connected";
    $("status").className = "ok";
    shell(runs);
    if ($("problem").dataset.offline) {
      $("problem").replaceChildren();
      delete $("problem").dataset.offline;
    }
    if (
      !force &&
      (sig === shown ||
        $("confirm").open ||
        dirty ||
        editing ||
        $("content").querySelector("details[open]"))
    )
      return;
    const pane = $("pane"),
      y = pane.scrollTop;
    let items;
    if (!id) items = [index(runs)];
    else if (view === "runs" && detail) items = runPage(detail, r);
    else if (view === "recipes" && detail)
      items = recipePage(rec, detail, rows);
    else if (view === "streams") {
      heading(id);
      const stream = rows.filter((r) => r.streams.includes(id));
      items = [runsTable(stream), usage(stream)];
    } else {
      heading("Unavailable");
      items = [empty("This item is unavailable in the selected project.")];
    }
    $("content").replaceChildren(...items.filter(Boolean));
    const restore = force ? positions.get(location.hash) || 0 : y;
    pane.scrollTop = restore;
    if (force && restore)
      requestAnimationFrame(() => {
        if (token === version && pane.scrollTop === 0) pane.scrollTop = restore;
      });
    shown = sig;
  } catch (e) {
    if (token !== version) return;
    $("status").className = "lost";
    $("status").textContent = "Disconnected";
    $("problem").dataset.offline = "1";
    problem(
      Error(
        e.name === "TypeError"
          ? "Cannot reach Flowfield. Check flowfield service status."
          : e.message,
      ),
      true,
    );
  }
}
function menu(open) {
  document.body.classList.toggle("open", open);
  $("menu").setAttribute("aria-expanded", String(open));
  document.querySelector("main").inert = open;
  if (open) $("project").focus();
  else $("menu").focus();
}
let previous = "";
function navigate() {
  if (dirty && !window.confirm("Discard the unsent review?")) {
    history.replaceState(null, "", previous);
    return;
  }
  if (previous) positions.set(previous, $("pane").scrollTop);
  previous = location.hash;
  dirty = editing = false;
  route = { project: "*", view: "runs", ...read() };
  if (!Object.hasOwn(views, route.view)) route.view = "runs";
  if (document.body.classList.contains("open")) menu(false);
  $("problem").replaceChildren();
  $("content").replaceChildren();
  $("actions").replaceChildren();
  heading(views[route.view]);
  filters();
  $("pane").focus({ preventScroll: true });
  refresh(true);
}
$("menu").onclick = () => menu(true);
$("shade").onclick = $("close").onclick = () => menu(false);
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && document.body.classList.contains("open"))
    menu(false);
});
window.addEventListener("resize", () => {
  if (innerWidth > 880 && document.body.classList.contains("open")) menu(false);
});
$("project").onchange = () =>
  (location.hash = href(route.view, { project: $("project").value }));
$("search").oninput = $("filter").onchange = () => {
  route.q = $("search").value;
  route.filter = $("filter").value;
  history.replaceState(null, "", href(route.view, route));
  previous = location.hash;
  refresh(true);
};
$("reload").onclick = () => {
  if (!dirty || window.confirm("Discard the unsent review?")) {
    dirty = false;
    refresh(true);
  }
};
$("content").onfocusin = (e) => {
  editing = e.target.matches("textarea,button,summary,a");
};
$("content").onfocusout = () => (editing = false);
window.addEventListener("beforeunload", (e) => {
  if (dirty) {
    e.preventDefault();
    e.returnValue = true;
  }
});
async function start() {
  const { ticket, ...destination } = read();
  if (ticket) {
    history.replaceState(null, "", href("runs", destination));
    cred = await post("/login", ticket);
    sessionStorage.setItem("session", cred);
  }
  window.addEventListener("hashchange", navigate);
  navigate();
  setInterval(() => {
    if (!document.hidden && cred) refresh();
  }, 3500);
}
start().catch((e) => problem(e));
