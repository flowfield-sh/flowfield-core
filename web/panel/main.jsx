import React, { useEffect, useState, useRef } from "react";
import { createRoot } from "react-dom/client";
import {
  BookOpen,
  BookMarked,
  Inbox,
  CirclePlay,
  ChartColumn,
  GitBranch,
  X,
  Menu,
} from "lucide-react";
import { cap, Confirm, views, href, post, RunLink } from "./shared";
import { Index } from "./lists";
import { Detail, Actions } from "./details";

const icons = {
  inbox: Inbox,
  runs: CirclePlay,
  recipes: BookMarked,
  streams: GitBranch,
  usage: ChartColumn,
};
function read() {
  const params = new URLSearchParams(location.hash.slice(1));
  const q = { view: "runs", project: "*" };
  for (const k of ["project", "view", "scope", "id", "step", "filter", "q"])
    if (params.has(k)) q[k] = params.get(k);
  for (const k of ["page", "size", "files", "steps", "usage"])
    if (/^[1-9][0-9]{0,8}$/.test(params.get(k))) q[k] = Number(params.get(k));
  if (!Object.hasOwn(views, q.view)) q.view = "runs";
  return q;
}
const pageKey = (r) =>
  JSON.stringify([r.view, r.project, r.id, r.scope, r.step]);
function Sidebar({ route: r, data, connected, close }) {
  return (
    <aside id="sidebar" aria-label="Flowfield">
      <header>
        <a
          href={href(r, "runs")}
          id="home"
          aria-label="Flowfield home"
          title="Home"
        >
          <img alt="" width={32} height={32} src="/mark.svg" />
        </a>
        <a
          id="docs"
          aria-label="Documentation"
          title="Documentation"
          rel="noreferrer"
          href="https://docs.flowfield.sh"
          target="_blank"
        >
          <BookOpen size={18} />
        </a>
        <button id="close" aria-label="Close navigation" onClick={close}>
          <X size={18} />
        </button>
      </header>
      <select
        aria-label="Project"
        id="project"
        value={r.project}
        onChange={(e) =>
          (location.hash = href(r, r.view, { project: e.target.value }))
        }
      >
        <option value="*">All projects</option>
        <option value="">Default</option>
        {data?.names.map((n) => (
          <option key={n}>{n}</option>
        ))}
      </select>
      <nav id="nav" aria-label="Main">
        {Object.entries(views).map(([k, v]) => {
          const Icon = icons[k];
          return (
            <a
              key={k}
              aria-current={r.view === k ? "page" : undefined}
              href={href(r, k)}
            >
              <Icon size={16} />
              {v}
              {k === "inbox" && data?.waiting > 0 && (
                <span className="count">{data.waiting}</span>
              )}
            </a>
          );
        })}
      </nav>
      <div id="recent">
        {data?.recent.length > 0 && <small>Recent runs</small>}
        {data?.recent.map((t) => (
          <RunLink key={t.id} route={r} r={t}>
            <span className={"dot " + t.state} />
            <span>{t.title}</span>
          </RunLink>
        ))}
      </div>
      <footer>
        <span
          role="status"
          id="status"
          className={
            connected === true ? "ok" : connected === false ? "lost" : ""
          }
        >
          {connected === true
            ? "Connected"
            : connected === false
              ? "Reconnecting…"
              : "Connecting…"}
        </span>
      </footer>
    </aside>
  );
}
function Filters({ route, set }) {
  if (route.id || route.view === "usage") return null;
  const options =
    route.view === "recipes"
      ? [
          ["", "Current"],
          ["store", "Saved"],
          ["registered", "Registered"],
          ["example", "Examples"],
          ["history", "All revisions"],
        ]
      : route.view === "runs"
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
            ].map((x) => [x, cap(x)]),
          ]
        : [];
  return (
    <div id="filters">
      <input
        type="search"
        id="search"
        aria-label="Search"
        placeholder={"Search " + views[route.view].toLowerCase()}
        value={route.q || ""}
        onChange={(e) => set({ q: e.target.value })}
      />
      {options.length > 0 && (
        <select
          id="filter"
          aria-label="Filter"
          value={route.filter || ""}
          onChange={(e) => set({ filter: e.target.value })}
        >
          {options.map(([k, v]) => (
            <option key={k} value={k}>
              {v}
            </option>
          ))}
        </select>
      )}
    </div>
  );
}
function App() {
  const [route, setRoute] = useState(read),
    [response, setResponse] = useState(null),
    [connected, connect] = useState(null),
    [error, fail] = useState(""),
    [issue, setIssue] = useState(""),
    [busy, setBusy] = useState(false),
    [modal, dialog] = useState(null),
    [draft, setDraft] = useState(null),
    [comparison, setComparison] = useState(null),
    [open, menu] = useState(false);
  const previous = useRef(location.hash),
    positions = useRef(new Map()),
    pane = useRef(null),
    restore = useRef(null);
  const invalidate = useRef(null);
  const key = JSON.stringify(route);
  const data = response?.key === key ? response.data : null;
  const title =
    route.step ||
    data?.row?.title ||
    (route.view === "streams" && route.id) ||
    views[route.view];
  const dirty = !!draft;
  // A checkout can move without any writes to the controller database.
  const reviewing = !!data?.run?.review_source;
  const watchingCommit = !!data?.run?.review_source?.head;
  useEffect(() => {
    if (!reviewing) return;
    const recheck = () => {
      if (!document.hidden) invalidate.current?.();
    };
    const poll = watchingCommit ? setInterval(recheck, 15000) : null;
    window.addEventListener("focus", recheck);
    document.addEventListener("visibilitychange", recheck);
    return () => {
      clearInterval(poll);
      window.removeEventListener("focus", recheck);
      document.removeEventListener("visibilitychange", recheck);
    };
  }, [reviewing, watchingCommit]);
  function change(fields) {
    const q = { ...route, ...fields, page: 1 };
    history.replaceState(null, "", href(route, route.view, q));
    previous.current = location.hash;
    setRoute(q);
    pane.current.scrollTop = 0;
  }
  useEffect(() => {
    document.title = title + " · Flowfield";
  }, [title]);
  useEffect(() => {
    const feed = new EventSource("/changes");
    feed.onmessage = () => {
      connect(true);
      invalidate.current?.();
    };
    feed.onerror = () => connect(false);
    return () => feed.close();
  }, []);
  useEffect(() => {
    const ctl = new AbortController();
    let dead = false,
      retry;
    let running = false,
      queued = false;
    async function fetchPage() {
      clearTimeout(retry);
      if (running) {
        queued = true;
        return;
      }
      running = true;

      try {
        const next = await post("/panel", route, false, ctl.signal);
        if (dead) return;
        next.received = Date.now();
        setResponse({ key, data: next });
        fail("");
      } catch (e) {
        if (dead) return;
        fail(
          e.name === "TypeError"
            ? "Waiting for Flowfield to reconnect."
            : e.message,
        );
        if (e.name === "TypeError" || e.name === "TimeoutError")
          retry = setTimeout(fetchPage, 2000);
      } finally {
        running = false;
        if (queued && !dead) {
          queued = false;
          void fetchPage();
        }
      }
    }
    const timer = setTimeout(fetchPage, route.q ? 100 : 0);
    invalidate.current = () => {
      clearTimeout(timer);
      void fetchPage();
    };
    return () => {
      dead = true;
      invalidate.current = null;
      ctl.abort();
      clearTimeout(timer);
      clearTimeout(retry);
    };
  }, [route, key]);
  useEffect(() => {
    if (data && restore.current != null) {
      pane.current.scrollTop = restore.current;
      restore.current = null;
    }
  }, [data]);
  useEffect(() => {
    function before(e) {
      if (dirty) {
        e.preventDefault();
        e.returnValue = true;
      }
    }
    function navigate() {
      const next = read(),
        leaving = pageKey(route) !== pageKey(next);
      if (leaving && dirty && !window.confirm("Discard the unsent review?")) {
        history.replaceState(null, "", previous.current);
        return;
      }
      positions.current.set(previous.current, pane.current.scrollTop);
      previous.current = location.hash;
      restore.current = positions.current.get(previous.current) ?? 0;
      if (leaving) setDraft(null);
      setIssue("");
      fail("");
      menu(false);
      setRoute(next);
      pane.current.focus({ preventScroll: true });
    }
    window.addEventListener("hashchange", navigate);
    window.addEventListener("beforeunload", before);
    return () => {
      window.removeEventListener("hashchange", navigate);
      window.removeEventListener("beforeunload", before);
    };
  }, [dirty, route]);
  useEffect(() => {
    const close = () => menu(false);
    const esc = (e) => {
      if (e.key === "Escape") close();
    };
    const resize = () => {
      if (innerWidth > 880) close();
    };
    document.body.classList.toggle("open", open);
    if (open) document.getElementById("project").focus();
    window.addEventListener("keydown", esc);
    window.addEventListener("resize", resize);
    return () => {
      window.removeEventListener("keydown", esc);
      window.removeEventListener("resize", resize);
    };
  }, [open]);
  async function act(fn) {
    if (busy) return;
    setBusy(true);
    setIssue("");
    try {
      await fn();
    } catch (e) {
      setIssue(e.message);
    } finally {
      setBusy(false);
    }
  }
  const confirm = (prompt, label) =>
    new Promise((resolve) => dialog({ prompt, label, resolve }));
  const props = {
    data,
    route,
    comparison,
    setComparison,
    draft,
    setDraft,
    confirm,
    busy,
    act,
  };
  return (
    <>
      <Sidebar
        route={route}
        data={response?.data}
        connected={connected}
        close={() => menu(false)}
      />
      <button
        id="shade"
        aria-label="Dismiss navigation"
        tabIndex={-1}
        onClick={() => menu(false)}
      />
      <main inert={open}>
        <header>
          <button
            aria-label="Open navigation"
            id="menu"
            aria-expanded={open}
            aria-controls="sidebar"
            onClick={() => menu(true)}
          >
            <Menu size={18} />
          </button>
          <div id="crumbs">
            {route.id && (
              <>
                <a href={href(route, route.view)}>{views[route.view]}</a>
                <small>/</small>
              </>
            )}
            {route.step && (
              <>
                <a
                  href={href(route, route.view, {
                    scope: route.scope,
                    id: route.id,
                  })}
                >
                  {data?.row?.title}
                </a>
                <small>/</small>
              </>
            )}
            <h1 title={title}>{title}</h1>
          </div>
          <div id="actions">
            <Actions {...props} />
          </div>
        </header>
        {(issue || error) && (
          <div role="alert" id="problem">
            {issue || error}
            {issue && <button onClick={() => setIssue("")}>Dismiss</button>}
          </div>
        )}
        <Filters route={route} set={change} />
        <div id="pane" ref={pane} tabIndex={-1}>
          <div id="content" key={pageKey(route)} aria-busy={!data}>
            {data ? (
              route.id ? (
                <Detail {...props} />
              ) : (
                <Index {...props} />
              )
            ) : (
              !error && <p className="empty">Loading…</p>
            )}
          </div>
        </div>
      </main>
      {modal && (
        <Confirm
          {...modal}
          onDone={(ok) => {
            modal.resolve(ok);
            dialog(null);
          }}
        />
      )}
    </>
  );
}
history.scrollRestoration = "manual";
createRoot(document.getElementById("app")).render(<App />);
