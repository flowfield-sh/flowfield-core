import { href } from "./routes";
import React from "react";
import {
  project,
  fmt,
  money,
  State,
  Stamp,
  Table,
  Duration,
  RunLink,
  RecipeLink,
  Fields,
  Pager,
  access,
  src,
} from "./shared";
export function Runs({ route, list, at, inbox }) {
  return (
    <section>
      <Table
        headers={[
          "Run",
          inbox ? "Question" : "State",
          "Steps",
          "Duration",
          "Started",
        ]}
        rows={list.rows.map((r) => [
          r.id,
          <>
            <RunLink route={route} r={r} />
            <small>
              {project(r)} · {r.id.slice(0, 8)}
              {r.pruned ? " · Files removed" : ""}
            </small>
          </>,
          inbox ? r.questions.join(" ") : <State value={r.state} />,
          r.passed + " / " + r.steps,
          <Duration value={r.elapsed} state={r.state} at={at} />,
          <Stamp at={r.created} />,
        ])}
      />
      <Pager route={route} data={list} name="Runs" />
    </section>
  );
}
export function Usage({ route, list, at }) {
  const s = list.stats;
  const amount = (value, n) => (
    <>
      {value}
      {list.total > 0 && (
        <small>
          {n} of {list.total} attempts
        </small>
      )}
    </>
  );
  const stats = [
    ["Runs", fmt(s.runs)],
    ["Waiting for review", fmt(s.waiting)],
    ["Worker attempts", fmt(list.total)],
    ["Tokens", amount(fmt(s.tokens), s.measured)],
    ["API estimate", amount(money(s.api), s.estimated)],
    ["Reported cost", amount(money(s.cost), s.priced)],
  ];
  return (
    <section className="usage">
      <Fields items={stats} stats />
      {list.total === 0 ? (
        <p className="empty">No worker attempts</p>
      ) : (
        <>
          <Table
            headers={[
              "Run",
              "Harness",
              "Model",
              "Tokens",
              "API estimate",
              ...(s.priced ? ["Reported cost"] : []),
              "Time",
            ]}
            rows={list.rows.map(({ run: r, attempt: a }) => {
              const o = a.session,
                est = o.api_estimate;
              return [
                r.id + "/" + a.worker,
                <>
                  <RunLink route={route} r={r} />
                  <small>{a.worker}</small>
                </>,
                o.harness,
                <div>
                  {o.reported_models?.join(", ") || o.requested_model || "—"}
                  {o.reported_models?.length ? (
                    <small>
                      {o.requested_model &&
                      o.requested_model !== o.reported_models.join(", ")
                        ? "Requested " + o.requested_model
                        : "Reported"}
                    </small>
                  ) : (
                    o.requested_model && <small>Requested</small>
                  )}
                </div>,
                <div>
                  {fmt(a.usage?.total)}
                  {a.usage?.cached != null && (
                    <small>{fmt(a.usage.cached)} cached</small>
                  )}
                </div>,
                money(est?.usd),
                ...(s.priced ? [money(o.reported_usd)] : []),
                <span className="duration">
                  <Duration value={a.elapsed} state={a.state} at={at} />
                </span>,
              ];
            })}
          />
          <Pager
            route={route}
            data={list}
            field={route.id ? "usage" : "page"}
            name="Usage"
          />
        </>
      )}
    </section>
  );
}
export function Index({ route, data }) {
  const { view } = route,
    { list, at } = data;
  if (view === "usage") return <Usage route={route} list={list} at={at} />;
  if (!list.total) {
    if (route.q || route.filter) return <p className="empty">No matches</p>;
    if (view === "inbox") return <p className="empty">No pending reviews</p>;
    if (view === "streams")
      return (
        <section>
          <h2>No workstreams</h2>
          <pre>flowfield stream NAME RUN_ID …</pre>
        </section>
      );
    if (view === "recipes")
      return (
        <section>
          <h2>No saved recipes</h2>
          <pre>flowfield save NAME FILE</pre>
        </section>
      );
    return (
      <section>
        <h2>No runs yet</h2>
        <a href={href(route, "recipes")}>Browse recipes</a>
      </section>
    );
  }
  if (view === "recipes")
    return (
      <section>
        <Table
          headers={["Recipe", "Project", "Source", "Steps", "Execution"]}
          rows={list.rows.map((r) =>
            r.error
              ? [
                  [r.project, r.source, r.name, "invalid"].join(":"),
                  <>
                    {r.name}
                    <small>{r.error}</small>
                  </>,
                  project(r),
                  src(r),
                  "—",
                  "Unavailable",
                ]
              : [
                  [r.project, r.source, r.name, r.hash].join(":"),
                  <>
                    <RecipeLink route={route} r={r} />
                    <small>
                      {r.name}
                      {r.revision ? " · v" + r.revision : ""}
                    </small>
                  </>,
                  project(r),
                  src(r) + (r.paused ? " · paused" : ""),
                  r.steps.length,
                  access(r),
                ],
          )}
        />
        <Pager route={route} data={list} name="Recipes" />
      </section>
    );
  if (view === "streams")
    return (
      <section>
        <Table
          headers={["Workstream", "Project", "Runs", "Waiting", "Latest run"]}
          rows={list.rows.map((r) => [
            r.project + ":" + r.name,
            <a href={href(route, "streams", { id: r.name, scope: r.project })}>
              {r.name}
            </a>,
            project(r),
            r.count,
            r.waiting,
            <State value={r.state} />,
          ])}
        />
        <Pager route={route} data={list} name="Workstreams" />
      </section>
    );
  return <Runs route={route} list={list} at={at} inbox={view === "inbox"} />;
}
