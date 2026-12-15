export const views = {
  inbox: "Inbox",
  runs: "Runs",
  recipes: "Recipes",
  streams: "Workstreams",
  usage: "Usage",
};

const pages = ["page", "files", "steps", "usage"];
const filters = ["q", "filter"];
const validPart = /^[a-zA-Z0-9_-]+$/;

export function href(route, view, options = {}) {
  const project = options.scope || (options.project ?? route.project);
  const parts = [];
  if (project === "") parts.push("default");
  else if (project !== "*") parts.push("projects", project);
  parts.push(view === "streams" ? "workstreams" : view);
  if (options.id) {
    if (view === "recipes") {
      const [source, name, hash] = options.id.split(":");
      parts.push(
        source === "store" ? "saved" : source,
        name,
        hash?.slice(0, 12),
      );
    } else parts.push(options.id);
    if (options.step) parts.push("steps", options.step);
  }
  if (parts.some((v) => !v || !validPart.test(v))) return "/runs";
  const query = new URLSearchParams();
  for (const k of filters) if (options[k]) query.set(k, options[k]);
  for (const k of pages) if (options[k] > 1) query.set(k, options[k]);
  if (options.size && Number(options.size) !== 25)
    query.set("size", options.size);
  return "/" + parts.join("/") + (query.size ? "?" + query : "");
}

export function read(url) {
  const parts = url.pathname.slice(1).split("/");
  const r = { project: "*" };
  if (parts[0] === "projects") {
    parts.shift();
    r.project = parts.shift();
  } else if (parts[0] === "default") {
    parts.shift();
    r.project = "";
  }
  const view = parts.shift() || "runs";
  r.view = view === "workstreams" ? "streams" : view;
  if (parts.length) {
    r.scope = r.project === "*" ? "" : r.project;
    if (r.view === "recipes") {
      const [source, name, revision] = parts.splice(0, 3);
      r.id = [source === "saved" ? "store" : source, name, revision].join(":");
    } else r.id = parts.shift();
    if (parts[0] === "steps") r.step = parts[1];
  }
  for (const k of filters)
    if (url.searchParams.has(k)) r[k] = url.searchParams.get(k);
  for (const k of pages) {
    const value = url.searchParams.get(k);
    if (/^[1-9][0-9]{0,8}$/.test(value)) r[k] = Number(value);
  }
  const size = Number(url.searchParams.get("size"));
  if ([10, 25, 50, 100].includes(size)) r.size = size;
  return r;
}

// Upgrade links copied from earlier dashboards without adding a history entry.
export function currentUrl() {
  let url = new URL(location.href);
  if (url.hash.startsWith("#view=")) {
    const old = Object.fromEntries(new URLSearchParams(url.hash.slice(1)));
    if (Object.hasOwn(views, old.view)) {
      url = new URL(href({ project: "*" }, old.view, old), url);
      history.replaceState(history.state, "", url);
    }
  }
  return url;
}

export function navigate(path) {
  window.dispatchEvent(new CustomEvent("panel:navigate", { detail: path }));
}
