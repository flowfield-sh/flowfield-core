"use strict";
const el = (id) => document.getElementById(id);
const data = JSON.parse(el("history-data").content.textContent);
const rows = data.runs.map((r) =>
  r.answerOnly && r.state === "passed" ? { ...r, state: "answered" } : r,
);
const node = (tag, text, cls) => {
  const n = document.createElement(tag);
  if (text != null) n.textContent = text;
  if (cls) n.className = cls;
  return n;
};
const count = (n, word, plural = word + "s") =>
  n + " " + (n === 1 ? word : plural);
const fmt = (n) => (n == null ? "—" : n.toLocaleString("en-US"));
const money = (n) =>
  n == null ? "—" : n > 0 && n < 0.01 ? "<$0.01" : "$" + n.toFixed(2);
const duration = (n) =>
  n < 1000
    ? n + " ms"
    : n < 60000
      ? (n / 1000).toFixed(1) + " s"
      : n < 3600000
        ? Math.floor(n / 60000) + "m " + (Math.floor(n / 1000) % 60) + "s"
        : Math.floor(n / 3600000) + "h " + (Math.floor(n / 60000) % 60) + "m";
const num = (values) => {
  const valid = values.filter((n) => n != null);
  return {
    value: valid.length ? valid.reduce((a, b) => a + b, 0) : null,
    n: valid.length,
  };
};
const formatDate = (t) =>
  new Date(t).toLocaleString(undefined, {
    month: "short",
    day: "numeric",
    year: "numeric",
    hour: "numeric",
    minute: "2-digit",
  });
const labels = {
  answered: "Answer ready",
  passed: "Passed",
  failed: "Failed",
  queued: "Queued",
  running: "Running",
  waiting: "Needs review",
  interrupted: "Interrupted",
  stopped: "Stopped",
  declined: "Declined",
  skipped: "Skipped",
};
const state = (s, t = labels[s]) => {
  const n = node("span", t, "state");
  n.dataset.state = s;
  return n;
};
const identity = (r, id = r.id) => JSON.stringify([r.project, id]);
const byId = new Map(rows.map((r) => [identity(r), r]));
const replaced = new Set();
for (const r of rows) {
  if (r.state !== "passed") continue;
  let p = r.parent;
  while (p && !replaced.has(identity(r, p))) {
    replaced.add(identity(r, p));
    p = byId.get(identity(r, p))?.parent;
  }
}
const needs = (r) =>
  r.state === "waiting" ||
  r.deliveries?.pending ||
  (["failed", "interrupted"].includes(r.state) && !replaced.has(identity(r)));
const runLink = (r) => {
  if (!r.report) return node("small", "Run " + r.id);
  const a = node("a", r.state === "waiting" ? "Review run" : "Open report");
  a.href = r.report;
  a.setAttribute("aria-label", a.textContent + " · " + r.title);
  return a;
};
const filters = ["query", "project", "stream", "period", "outcome"];
const params = new URLSearchParams(location.hash.slice(1));
for (const [id, values] of [
  ["project", rows.map((r) => r.project ?? "~")],
  ["stream", rows.flatMap((r) => r.streams)],
  ["outcome", rows.map((r) => r.state)],
]) {
  for (const v of [...new Set(values)].sort()) {
    const opt = node(
      "option",
      id === "outcome"
        ? labels[v]
        : id === "project" && v === "~"
          ? "Current store"
          : v,
    );
    opt.value = v;
    el(id).append(opt);
  }
}
for (const id of filters) el(id).value = params.get(id) || "";
el("refresh").textContent =
  "flowfield" +
  (data.scope ? " --project=" + data.scope : "") +
  " dashboard" +
  (data.projects ? " --projects" : "") +
  (data.repository ? " --repo ." : "");
const details = (r) => {
  const d = node("details"),
    line = node("summary"),
    title = node("b", r.title);
  const meta = [r.project, ...r.streams, formatDate(r.created)]
    .filter(Boolean)
    .join(" · ");
  title.append(node("small", meta));
  const measured = num(r.attempts.map((a) => a.usage?.total));
  const tokens = r.attempts.length
    ? fmt(measured.value) +
      " tokens" +
      (measured.n && measured.n < r.attempts.length ? "*" : "")
    : r.activeWorkers
      ? "Worker active"
      : r.commands
        ? count(r.commands, "command")
        : r.reused
          ? count(r.reused, "reused step")
          : count(r.files, "output");
  line.append(
    title,
    state(r.state),
    node("small", tokens),
    node("time", duration(r.elapsed)),
  );
  const body = node("div", null, "detail");
  const outcome = [
    r.passed + " of " + r.steps + " steps passed",
    count(r.files, "output"),
  ];
  if (r.reused) outcome.push(r.reused + " reused");
  if (replaced.has(identity(r)) && r.state === "failed")
    outcome.push("A later run passed");
  if (r.reviewMs) outcome.push(duration(r.reviewMs) + " in review");
  body.append(node("p", outcome.join(" · ")));
  if (r.decision) body.append(node("p", "Decision · " + r.decision));
  if (r.deliveries)
    body.append(
      node("p", deliveryLine(r.deliveries.pending, r.deliveries.confirmed)),
    );
  if (r.state === "answered")
    body.append(
      node("p", "Read the worker’s answer before deciding whether to proceed."),
    );
  if (r.failed.length) body.append(node("p", "Check " + r.failed.join(", ")));
  for (const q of r.questions) body.append(node("p", q));
  for (const a of r.attempts) {
    const s = a.session,
      w = node("div", null, "worker"),
      u = a.usage;
    const facts = [
      [
        a.worker + " · " + labels[a.state],
        s.harness +
          " " +
          (s.harness_version || "") +
          " · " +
          duration(a.elapsed),
      ],
      [
        "Requested",
        [
          s.requested_model || "Default",
          s.requested_effort || "Default effort",
        ].join(" · "),
      ],
      [
        "Reported",
        [
          s.reported_models?.join(", ") || "Unknown",
          s.reported_efforts?.join(", ") || "Unknown effort",
        ].join(" · "),
      ],
      ["Input / output", fmt(u?.input) + " / " + fmt(u?.output)],
      ["Cached input", fmt(u?.cached)],
      ["Reported cost", money(s.reported_usd)],
    ];
    if (s.reasoning_output_tokens != null)
      facts.push(["Reasoning output", fmt(s.reasoning_output_tokens)]);
    for (const [key, value] of facts) {
      const cell = node("div");
      cell.append(node("small", key), node("span", value));
      w.append(cell);
    }
    body.append(w);
  }
  body.append(runLink(r));
  d.append(line, body);
  return d;
};
function models(attempts) {
  const box = el("models");
  box.replaceChildren();
  if (!attempts.length) return;
  box.append(
    node("h2", "Worker usage"),
    node(
      "p",
      "Grouped by request. " +
        attempts.filter((a) => a.session.reported_models).length +
        " of " +
        count(attempts.length, "attempt") +
        " reported a model. Expand a run to compare.",
      "hint",
    ),
  );
  const groups = new Map();
  for (const a of attempts) {
    const s = a.session;
    const key = JSON.stringify([
      s.harness,
      s.requested_model,
      s.requested_effort,
    ]);
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(a);
  }
  const table = node("table"),
    head = table.createTHead().insertRow(),
    body = table.createTBody();
  const columns = [
    "Request",
    "Steps passed",
    "Tokens",
    "Cached input",
    "Reported cost",
    "Worker time",
  ];
  for (const t of columns) head.append(node("th", t));
  const metrics = [...groups.values()].map((items) => {
    const s = items[0].session;
    const name = node("div", s.requested_model || "Default model");
    name.append(
      node(
        "small",
        s.harness + " · " + (s.requested_effort || "Default effort"),
      ),
    );
    const measure = (get, format) => {
      const v = num(items.map(get));
      return format(v.value) + (v.n && v.n < items.length ? "*" : "");
    };
    const values = [
      name,
      items.filter((a) => a.state === "passed").length + " / " + items.length,
      measure((a) => a.usage?.total, fmt),
      measure((a) => a.usage?.cached, fmt),
      measure((a) => a.session.reported_usd, money),
      duration(num(items.map((a) => a.elapsed)).value),
    ];
    return { values, tokens: num(items.map((a) => a.usage?.total)).value };
  });
  metrics.sort((a, b) => (b.tokens ?? -1) - (a.tokens ?? -1));
  for (const { values, tokens } of metrics) {
    const line = body.insertRow();
    values.forEach((v, i) => {
      const cell = line.insertCell();
      cell.dataset.heading = columns[i];
      cell.append(v);
      if (i === 2 && tokens != null && metrics[0].tokens > 0) {
        const bar = node("progress", null, "gauge");
        bar.max = metrics[0].tokens;
        bar.value = tokens;
        bar.setAttribute("aria-label", "Tokens relative to the largest group");
        cell.append(bar);
      }
    });
  }
  box.append(
    table,
    node(
      "p",
      "* Partial measurement. Cached input is included in tokens. Worker time adds individual attempts, including overlapping ones.",
      "hint",
    ),
  );
}
let limit = 25;
function render() {
  const f = Object.fromEntries(filters.map((id) => [id, el(id).value]));
  const list = rows.filter(
    (r) =>
      (!f.project || f.project === (r.project ?? "~")) &&
      (!f.stream || r.streams.includes(f.stream)) &&
      (!f.period || r.created >= data.at - Number(f.period) * 86400000) &&
      (!f.outcome || r.state === f.outcome) &&
      [
        r.title,
        ...r.streams,
        ...r.attempts.flatMap((a) => [
          a.session.requested_model,
          ...(a.session.reported_models || []),
        ]),
      ]
        .join(" ")
        .toLowerCase()
        .includes(f.query.trim().toLowerCase()),
  );
  el("content").hidden = !list.length;
  el("empty").hidden = !!list.length;
  el("empty").textContent = rows.length
    ? "No runs match these filters."
    : "No work recorded in this store yet.";
  const open = list
    .filter(needs)
    .sort(
      (a, b) => Number(b.state === "waiting") - Number(a.state === "waiting"),
    );
  const decisions = el("decision");
  decisions.replaceChildren();
  if (open.length) {
    decisions.append(node("h2", "Needs attention · " + open.length));
    for (const r of open.slice(0, 3)) {
      const item = node("div", null, "call"),
        label = node("div");
      label.append(
        node("b", r.title),
        node(
          "span",
          r.questions.join(" · ") ||
            (r.deliveries?.pending
              ? "Check the destination before confirming delivery."
              : "") ||
            (r.state === "interrupted"
              ? "Check external effects before repeating."
              : "Failed steps · " + r.failed.join(", ")),
        ),
      );
      item.append(label, runLink(r));
      decisions.append(item);
    }
    if (open.length > 3)
      decisions.append(
        node("small", count(open.length - 3, "more run") + " below"),
      );
  }
  const attempts = list.flatMap((r) => r.attempts);
  const measured = num(attempts.map((a) => a.usage?.total)),
    priced = num(attempts.map((a) => a.session.reported_usd));
  const coverage = (n) =>
    attempts.length
      ? n + " of " + count(attempts.length, "worker attempt")
      : "No worker attempts";
  const times = attempts.map((a) => a.elapsed);
  const stats = [
    ["Tokens", fmt(measured.value), coverage(measured.n)],
    ["Reported cost", money(priced.value), coverage(priced.n)],
    [
      "Worker time",
      times.length ? duration(num(times).value) : "—",
      "Sum across attempts",
    ],
  ];
  el("overview").replaceChildren(
    ...stats.map(([k, v, caption]) => {
      const div = node("div");
      div.append(node("span", k), node("b", v), node("small", caption));
      return div;
    }),
  );
  const parts = [node("b", count(list.length, "run"))];
  for (const key in labels) {
    const n = list.filter((r) => r.state === key).length;
    if (n) parts.push(state(key, n + " " + labels[key].toLowerCase()));
  }
  el("outcomes").replaceChildren(...parts);
  const recent = list.slice(0, Math.min(limit, 40)).reverse();
  const activity = el("activity");
  activity.replaceChildren();
  el("selection").textContent =
    "Latest " + count(recent.length, "run") + " · oldest to newest";
  const container = el("results");
  container.replaceChildren(...list.slice(0, limit).map(details));
  for (const [i, r] of recent.entries()) {
    const button = node("button");
    button.type = "button";
    button.dataset.state = r.state;
    button.title =
      r.title + " · " + labels[r.state] + " · " + formatDate(r.created);
    button.setAttribute("aria-label", button.title);
    button.onfocus = button.onmouseenter = () => {
      el("selection").textContent = button.title;
    };
    button.onclick = () => {
      const d = container.children[recent.length - i - 1];
      d.open = true;
      d.querySelector("summary").focus();
      d.scrollIntoView({ block: "center" });
    };
    activity.append(button);
  }
  el("more").hidden = list.length <= limit;
  models(attempts);
}
el("more").onclick = () => {
  const old = Array.from(el("results").children).map((n) => n.open);
  limit += 25;
  render();
  old.forEach((v, i) => {
    el("results").children[i].open = v;
  });
  el("results").children[old.length]?.querySelector("summary").focus();
};
function change() {
  limit = 25;
  const params = new URLSearchParams();
  for (const id of filters) if (el(id).value) params.set(id, el(id).value);
  render();
  try {
    history.replaceState(null, "", "#" + params.toString());
  } catch {}
}
for (const id of filters) el(id).addEventListener("input", change);
el("reset").onclick = () => {
  for (const id of filters) el(id).value = "";
  change();
};
const sourceLabel = {
  store: "Saved here",
  example: "Built-in example",
  repository: "Git repository",
  workflow: "Registered workflow",
};
const shelfFilters = ["find", "scope", "origin"];
const inStore = (item) => item.project ?? "~";
const inProject = (item) => item.project || data.scope || "Current store";
const asLink = (text, values) => {
  const a = node("a", text);
  a.href = "#" + new URLSearchParams(values);
  return a;
};
const cell = (label, caption, cls) => {
  const n = node("div", label, cls);
  if (caption) n.append(node("small", caption));
  return n;
};
const titleCell = (label, caption) => {
  const n = node("b", label);
  n.append(node("small", caption));
  return n;
};
const box = (line, body) => {
  const d = node("details");
  d.append(line, body);
  return d;
};
const deliveryLine = (pending, confirmed) =>
  [
    pending ? pending + " awaiting delivery confirmation" : "",
    confirmed
      ? count(confirmed, "confirmed delivery", "confirmed deliveries")
      : "",
  ]
    .filter(Boolean)
    .join(" · ");
const recipeRows = new Map();
for (const r of rows) {
  for (const h of new Set([r.recipeHash, r.resolvedHash].filter(Boolean))) {
    const key = identity(r, h);
    if (!recipeRows.has(key)) recipeRows.set(key, []);
    recipeRows.get(key).push(r);
  }
}
function recipeCard(item) {
  const workflow = item.source === "workflow";
  const matching = recipeRows.get(identity(item, item.hash)) || [];
  const line = node("summary"),
    body = node("section");
  const access =
    [
      item.host ? "Host commands" : "",
      item.agents ? count(item.agents, "worker") : "",
      item.steps.some((s) => s.kind === "container") ? "Docker" : "",
    ]
      .filter(Boolean)
      .join(" · ") || "No commands";
  const ref = workflow
    ? item.name
    : item.source !== "store"
      ? item.reference
      : "@" + item.name;
  const version = workflow
    ? item.paused
      ? "Paused"
      : "Registered"
    : item.source === "example"
      ? "Bundled"
      : item.commit
        ? "Commit " + item.commit.slice(0, 8)
        : "Version " + item.revision + (item.current ? "" : " · Earlier");
  line.append(
    titleCell(
      item.title,
      ref + (item.source === "example" ? "" : " · " + inProject(item)),
    ),
    cell(sourceLabel[item.source], version),
    cell(count(item.steps.length, "step"), access),
    cell(
      count(matching.length, "run"),
      matching.length ? labels[matching[0].state] : "No matches",
      "status",
    ),
  );
  if (item.description) body.append(node("p", item.description));
  if (item.tags.length) body.append(node("p", item.tags.join(" · "), "hint"));
  if (workflow)
    body.append(
      node(
        "p",
        "Dispatch uses the registered snapshot. " +
          (item.paused
            ? "New dispatches are paused."
            : item.interval_s
              ? "Scheduled runs remaining · " + item.remaining
              : "Each dispatch requires a request key."),
      ),
    );
  if (item.event)
    body.append(
      node("h3", "Event fields"),
      node(
        "p",
        Object.entries(item.event)
          .map(([k, v]) => k + " (" + v + ")")
          .join(", "),
      ),
    );
  const ol = node("ol");
  for (const s of item.steps) {
    const env = {
      event: "Input",
      review: "Review question",
      pin: "Saved files",
      capture: "Capture",
      worker:
        (s.harness || "Native") + " · " + (s.write ? "Can edit" : "Read only"),
      container: "Docker · " + s.image,
      host: "Host command",
    }[s.kind];
    const info = [
      s.needs.length ? "After " + s.needs.join(", ") : "Ready at start",
      s.outputs ? count(s.outputs, "output") : "",
      s.removals ? count(s.removals, "removal") : "",
    ];
    const li = node("li");
    li.append(
      node("b", s.id),
      node("span", env),
      node("small", info.filter(Boolean).join(" · ")),
    );
    ol.append(li);
  }
  body.append(ol);
  const selected = item.project || data.scope;
  const prefix = selected ? "flowfield --project=" + selected : "flowfield";
  if (!workflow) {
    body.append(
      node("h3", "Inspect this version"),
      node(
        "pre",
        prefix +
          " plan " +
          item.reference +
          (item.commit ? " --repo . --at " + item.commit : ""),
      ),
    );
  } else {
    body.append(node("h3", "Registered snapshot"), node("code", item.snapshot));
    if (item.origin && byId.has(identity(item, item.origin)))
      body.append(node("br"), runLink(byId.get(identity(item, item.origin))));
  }
  if (matching.length) {
    body.append(node("h3", "Recent runs with this plan"));
    for (const r of matching.slice(0, 4)) {
      const p = node(
        "p",
        formatDate(r.created) + " · " + labels[r.state] + " · ",
      );
      p.append(runLink(r));
      body.append(p);
    }
  }
  return box(line, body);
}
const groups = new Map();
for (const r of rows)
  for (const name of r.streams) {
    const k = identity(r, name);
    if (!groups.has(k)) groups.set(k, { name, project: r.project, items: [] });
    groups.get(k).items.push(r);
  }
function streamCard({ name, project, items }) {
  const r = items[0],
    line = node("summary"),
    body = node("section");
  const waiting = items.filter((x) => x.state === "waiting"),
    failed = items.filter((x) => ["interrupted", "failed"].includes(x.state));
  const sum = (fn) => items.reduce((v, x) => v + fn(x), 0);
  const review = sum((x) => x.reviewMs),
    pending = sum((x) => x.deliveries?.pending || 0),
    confirmed = sum((x) => x.deliveries?.confirmed || 0);
  const actions = [];
  if (waiting.length) actions.push(count(waiting.length, "open question"));
  if (pending) actions.push(pending + " to confirm");
  line.append(
    titleCell(name, inProject(r) + " · " + r.title),
    cell(labels[r.state], "Latest run"),
    cell(count(items.length, "run"), formatDate(r.created)),
    cell(actions.join(" · ") || r.decision || "View history", null, "status"),
  );
  const workers = items.flatMap((x) => x.attempts),
    tokens = num(workers.map((x) => x.usage?.total));
  const facts = node("div", null, "worker");
  facts.append(
    cell(duration(review), "Time in review"),
    cell(count(failed.length, "failed or interrupted run"), "Full history"),
    cell(
      count(workers.length, "worker attempt"),
      tokens.n ? fmt(tokens.value) + " tokens · " + tokens.n + " measured" : "",
    ),
  );
  body.append(facts);
  if (r.approvalMs != null)
    body.append(
      node(
        "p",
        "Time to approval on the latest run · " + duration(r.approvalMs),
      ),
    );
  if (pending || confirmed)
    body.append(node("p", deliveryLine(pending, confirmed)));
  for (const x of waiting.slice(0, 3)) {
    const p = node("p", x.questions.join(" · ") + " ");
    p.append(runLink(x));
    body.append(p);
  }
  if (r.decision) body.append(node("p", "Latest run decision · " + r.decision));
  body.append(
    asLink("View all runs", { stream: name, project: project ?? "~" }),
  );
  return box(line, body);
}
const allItems = [...data.recipes, ...groups.values()];
for (const project of [...new Set(allItems.map(inStore))].sort()) {
  const opt = node("option", project === "~" ? "Current store" : project);
  opt.value = project;
  el("scope").append(opt);
}
let view = "runs";
function browse() {
  const recipes = view === "recipes";
  el("originLabel").hidden = el("olderLabel").hidden = !recipes;
  el("findLabel").textContent = recipes
    ? "Search recipes"
    : "Search workstreams";
  el("find").placeholder = recipes
    ? "Name, purpose, tag or step"
    : "Workstream or run title";
  el("intro").textContent = recipes
    ? "Saved recipes can run on new code. Registered workflows use a fixed snapshot. Expand an entry to see its steps and access."
    : "Follow a request across runs. An open question or unconfirmed delivery can belong to an earlier run.";
  const words = el("find").value.toLowerCase().trim().split(/\s+/);
  const results = (recipes ? data.recipes : [...groups.values()]).filter(
    (x) => {
      if (el("scope").value && el("scope").value !== inStore(x)) return false;
      if (
        recipes &&
        ((el("origin").value && x.source !== el("origin").value) ||
          (!el("older").checked && x.current === false))
      )
        return false;
      const search = [
        x.name,
        inProject(x),
        ...(recipes
          ? [
              x.description,
              x.title,
              x.reference,
              sourceLabel[x.source],
              ...x.tags,
              ...x.steps.map((s) => s.id),
            ]
          : x.items.map((r) => r.title)),
      ]
        .join(" ")
        .toLowerCase();
      return words.every((w) => search.includes(w));
    },
  );
  el("match").textContent = recipes
    ? count(results.length, "entry", "entries")
    : count(results.length, "workstream");
  el("entries").replaceChildren(
    ...results.map(recipes ? recipeCard : streamCard),
  );
  const note = el("guidance");
  note.replaceChildren();
  if (recipes)
    note.append(
      node("b", "Save a recipe"),
      node("pre", "flowfield save NAME FILE"),
      node(
        "p",
        "Saving stores the steps in this project. Your agent still needs permission to run them. Matching runs use the same plan and can have different source files or inputs.",
      ),
    );
  else if (!results.length)
    note.append(
      node("p", "Group related attempts by name."),
      node("pre", "flowfield stream NAME RUN_ID ..."),
    );
}
function locationChanged() {
  const params = new URLSearchParams(location.hash.slice(1));
  view = ["recipes", "streams"].includes(params.get("view"))
    ? params.get("view")
    : "runs";
  for (const a of document.querySelectorAll("#views a")) {
    if (a.dataset.view === view) a.setAttribute("aria-current", "page");
    else a.removeAttribute("aria-current");
  }
  const runs = view === "runs";
  el("history").hidden = !runs;
  el("browse").hidden = runs;
  if (!runs) {
    for (const id of shelfFilters) el(id).value = params.get(id) || "";
    el("older").checked = params.has("older");
    browse();
  } else {
    el("entries").replaceChildren();
    for (const id of filters) el(id).value = params.get(id) || "";
    limit = 25;
    render();
  }
}
function filterShelf() {
  const params = new URLSearchParams({ view });
  for (const id of shelfFilters) if (el(id).value) params.set(id, el(id).value);
  if (el("older").checked) params.set("older", "1");
  browse();
  try {
    history.replaceState(null, "", "#" + params);
  } catch {}
}
for (const id of [...shelfFilters, "older"])
  el(id).addEventListener("input", filterShelf);
el("clearShelf").onclick = () => {
  for (const id of shelfFilters) el(id).value = "";
  el("older").checked = false;
  filterShelf();
};
// Apply view changes before the next keystroke, including on local file URLs.
document.addEventListener("click", (e) => {
  const link = e.target.closest('a[href^="#"]');
  if (
    !link ||
    e.button !== 0 ||
    e.altKey ||
    e.ctrlKey ||
    e.metaKey ||
    e.shiftKey
  )
    return;
  try {
    history.pushState(null, "", link.hash);
  } catch {
    return;
  }
  e.preventDefault();
  locationChanged();
  if (!link.closest("#views")) {
    el("query").focus();
    window.scrollTo(0, 0);
  }
});
window.addEventListener("hashchange", locationChanged);
locationChanged();
