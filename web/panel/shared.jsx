import React, { useEffect, useRef, useState } from "react";
import {
  ChevronRight,
  ChevronLeft,
  ChevronsLeft,
  ChevronsRight,
} from "lucide-react";
export const views = {
  inbox: "Inbox",
  runs: "Runs",
  recipes: "Recipes",
  streams: "Workstreams",
  usage: "Usage",
};
export const fmt = (n) => (n == null ? "—" : Number(n).toLocaleString());
export const money = (n) =>
  n == null ? "—" : n > 0 && n < 0.0001 ? "<$0.0001" : "$" + n.toFixed(4);
export const cap = (t) =>
  t.charAt(0).toUpperCase() + t.slice(1).replaceAll("_", " ");
export const project = (r) => r.project || "Default";
export const src = (r) =>
  ({ store: "Saved", registered: "Registered", example: "Example" })[r.source];
export const access = (r) =>
  [
    r.host && "Host",
    r.agents > 0 && "Agent",
    r.steps.some((s) => s.image) && "Docker",
  ]
    .filter(Boolean)
    .join(", ") || "—";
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
export function Duration({ value, state, at }) {
  const [now, setNow] = useState(Date.now);
  const live = ["running", "waiting", "queued"].includes(state);
  useEffect(() => {
    if (live) {
      const timer = setInterval(() => setNow(Date.now()), 1000);
      return () => clearInterval(timer);
    }
  }, [live]);
  return time(
    value == null ? null : value + (live ? Math.max(0, now - at) : 0),
  );
}
export function Stamp({ at }) {
  const d = new Date(at);
  return (
    <time dateTime={d.toISOString()} title={d.toString()}>
      {d.toLocaleString(undefined, {
        month: "short",
        day: "numeric",
        hour: "numeric",
        minute: "2-digit",
      })}
    </time>
  );
}
export function State({ value }) {
  return (
    <span className="state">
      <span className={"dot " + value} />
      {cap(value)}
    </span>
  );
}
export function Fields({ items, stats }) {
  return (
    <dl className={stats ? "stats" : ""}>
      {items
        .filter(([, v]) => v != null)
        .map(([k, v]) => (
          <div key={k}>
            <dt>{k}</dt>
            <dd>{v}</dd>
          </div>
        ))}
    </dl>
  );
}
export function Table({ headers, rows }) {
  if (!rows.length) return <p className="empty">No matches</p>;
  return (
    <div className="grid">
      <table>
        <thead>
          <tr>
            {headers.map((h) => (
              <th key={h}>{h}</th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map(([id, ...cells]) => (
            <tr
              key={id}
              onClick={(e) => {
                if (
                  !e.target.closest("a,button") &&
                  !window.getSelection().toString()
                )
                  e.currentTarget.querySelector("a")?.click();
              }}
            >
              {cells.map((v, i) => (
                <td key={headers[i]} data-label={headers[i]}>
                  {v ?? "—"}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
export const href = (route, view, args = {}) =>
  "#" + new URLSearchParams({ view, project: route.project, ...args });
export function RunLink({ route, r, children }) {
  return (
    <a
      href={href(route, "runs", { id: r.id, scope: r.project ?? "" })}
      title={r.title + " · " + project(r)}
    >
      {children ?? r.title}
    </a>
  );
}
export function RecipeLink({ route, r, children }) {
  return (
    <a
      href={href(route, "recipes", {
        id: [r.source, r.name, r.hash].join(":"),
        scope: r.project ?? "",
      })}
    >
      {children ?? r.title}
    </a>
  );
}
export function Pager({ route, data, field = "page", name }) {
  const { total, page, size } = data;
  const last = Math.ceil(total / size);
  if (total <= 10) return null;
  const jump = (n) =>
    location.assign(href(route, route.view, { ...route, [field]: n }));
  return (
    <div className="pager" role="group" aria-label={name + " pagination"}>
      <label>
        Rows{" "}
        <select
          aria-label={name + " rows per page"}
          value={size}
          onChange={(e) => {
            location.hash = href(route, route.view, {
              ...route,
              page: 1,
              files: 1,
              steps: 1,
              usage: 1,
              size: e.target.value,
            });
          }}
        >
          {[10, 25, 50, 100].map((n) => (
            <option key={n}>{n}</option>
          ))}
        </select>
      </label>
      <span aria-live="polite">
        {fmt((page - 1) * size + 1)}–{fmt(Math.min(page * size, total))} of{" "}
        {fmt(total)}
      </span>
      <div className="row">
        {[
          [ChevronsLeft, "First", 1, page === 1],
          [ChevronLeft, "Previous", page - 1, page === 1],
          [ChevronRight, "Next", page + 1, page === last],
          [ChevronsRight, "Last", last, page === last],
        ].map(([Icon, label, n, disabled]) => (
          <button
            key={label}
            title={label + " page"}
            aria-label={label + " page"}
            disabled={disabled}
            onClick={() => jump(n)}
          >
            <Icon size={16} />
          </button>
        ))}
      </div>
    </div>
  );
}
export async function post(path, body, raw = false, signal) {
  const r = await fetch(path, {
    method: "POST",
    body: JSON.stringify(body),
    headers: { "Content-Type": "application/json" },
    signal: signal
      ? AbortSignal.any([signal, AbortSignal.timeout(30000)])
      : AbortSignal.timeout(30000),
  });
  if (!r.ok)
    throw Error(
      (await r.json().catch(() => null))?.error ||
        "Request failed (" + r.status + ")",
    );
  return raw ? r.blob() : r.json();
}
export const api = (route, action, raw, signal) =>
  post("/api", { project: route.scope || null, action }, raw, signal);
export async function download(route, action, name) {
  const a = document.createElement("a");
  a.href = URL.createObjectURL(await api(route, action, true));
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 5000);
}
export function Confirm({ prompt, label, onDone }) {
  const d = useRef(null);
  useEffect(() => {
    d.current.showModal();
  }, []);
  return (
    <dialog
      id="confirm"
      ref={d}
      aria-labelledby="prompt"
      onClose={() => onDone(d.current.returnValue === "ok")}
    >
      <form method="dialog">
        <h2 id="prompt">{prompt}</h2>
        <div className="row">
          <button value="cancel">Cancel</button>
          <button className="primary" id="accept" value="ok">
            {label}
          </button>
        </div>
      </form>
    </dialog>
  );
}
