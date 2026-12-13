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
const count = (n, word) => n + " " + word + (n === 1 ? "" : "s");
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
  "flowfield dashboard" + (data.projects ? " --projects" : "");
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
  body.append(node("p", outcome.join(" · ")));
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
render();
