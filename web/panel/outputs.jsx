import React, { useState, useEffect, useMemo, useRef } from "react";
import Markdown from "react-markdown";
import gfm from "remark-gfm";
import Papa from "papaparse";
import { Pager, api, download, fmt } from "./shared";

const media = new Map(
  Object.entries({
    png: "image/png",
    jpg: "image/jpeg",
    jpeg: "image/jpeg",
    webp: "image/webp",
    gif: "image/gif",
    avif: "image/avif",
    webm: "video/webm",
    mp4: "video/mp4",
    mov: "video/quicktime",
    mp3: "audio/mpeg",
    wav: "audio/wav",
    ogg: "audio/ogg",
    m4a: "audio/mp4",
  }),
);
const maxDownload = 32 * 1024 * 1024;
const ext = (f) => f.name.split(".").at(-1).toLowerCase();
const label = (f) => f.name.replace(/^artifacts\//, "");
const same = (a, b) =>
  a?.scope === b.scope &&
  a?.id === b.id &&
  a?.step === b.step &&
  a?.name === b.name &&
  a.hash === b.hash;
const request = (f) => ({
  op: "download",
  id: f.id,
  step: f.step,
  file: f.name,
});

// Fetch only while mounted. Comparisons retain file identifiers, never blobs.
function useFile({ scope, id, step, name }, mime) {
  const [file, set] = useState(null);
  useEffect(() => {
    const controller = new AbortController();
    let url;
    async function load() {
      const blob = await api(
        { scope },
        request({ id, step, name }),
        true,
        controller.signal,
      );
      if (controller.signal.aborted) return;
      if (mime) {
        url = URL.createObjectURL(blob.slice(0, blob.size, mime));
        set({ url });
      } else {
        const text = new TextDecoder("utf-8", { fatal: true }).decode(
          await blob.arrayBuffer(),
        );
        if (text.includes(String.fromCharCode(0))) throw new TypeError();
        if (!controller.signal.aborted) set({ text });
      }
    }
    load().catch((e) => {
      if (!controller.signal.aborted)
        set({
          error:
            e instanceof TypeError
              ? "Unable to display this file as text."
              : e.message,
        });
    });
    return () => {
      controller.abort();
      if (url) URL.revokeObjectURL(url);
    };
  }, [scope, id, step, name, mime]);
  return file;
}

function Media({ f }) {
  const mime = media.get(ext(f));
  const file = useFile(f, mime);
  const [failed, fail] = useState(false);
  if (!file) return <small>Loading…</small>;
  if (file.error || failed)
    return (
      <small>{file.error || "This browser can’t display the file."}</small>
    );
  const props = { src: file.url, onError: () => fail(true) };
  if (mime.startsWith("image/"))
    return <img {...props} className="evidence-image" alt={label(f)} />;
  const Player = mime.startsWith("audio/") ? "audio" : "video";
  return (
    <Player
      {...props}
      controls
      preload="metadata"
      playsInline
      aria-label={label(f)}
    />
  );
}

function Pages({ page, set, total }) {
  if (total <= 1) return null;
  return (
    <div className="row">
      <button disabled={!page} onClick={() => set(page - 1)}>
        Previous
      </button>
      <small>
        Page {fmt(page + 1)} of {fmt(total)}
      </small>
      <button disabled={page + 1 >= total} onClick={() => set(page + 1)}>
        Next
      </button>
    </div>
  );
}

function Plain({ text }) {
  const [page, set] = useState(0);
  const offsets = useMemo(() => {
    const positions = [0];
    for (let i = 65536; i < text.length; i += 65536) {
      if (text.charCodeAt(i) >= 0xdc00 && text.charCodeAt(i) <= 0xdfff) i++;
      positions.push(i);
    }
    return positions;
  }, [text]);
  return (
    <>
      <Pages page={page} set={set} total={offsets.length} />
      <pre key={page}>
        {text.slice(offsets[page], offsets[page + 1]) || "Empty file"}
      </pre>
    </>
  );
}

function Rows({ rows }) {
  const [page, set] = useState(0);
  return (
    <>
      <Pages page={page} set={set} total={Math.ceil(rows.length / 50)} />
      <div className="report">
        <table>
          <tbody>
            {rows.slice(page * 50, page * 50 + 50).map((row, i) => (
              <tr key={i}>
                {row.map((cell, j) => (
                  <td key={j}>{cell}</td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </>
  );
}

// Project content is untrusted. No raw HTML, active links or embedded requests.
const plugins = [gfm];
const markdownComponents = {
  a: ({ children }) => <span>{children}</span>,
  img: ({ alt }) => <em>{alt}</em>,
};
class ReportBoundary extends React.Component {
  state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  render() {
    return this.state.failed ? (
      <Plain text={this.props.text} />
    ) : (
      this.props.children
    );
  }
}

function format(text, type) {
  // Keep complex parsing bounded. Larger files still have their entire source.
  if (!text || text.length > 262144 || new Blob([text]).size > 262144)
    return null;
  if (["md", "markdown"].includes(type))
    return (
      <div className="report">
        <Markdown
          skipHtml
          remarkPlugins={plugins}
          components={markdownComponents}
        >
          {text}
        </Markdown>
      </div>
    );
  if (type === "json") {
    try {
      // Preserve number spelling, duplicate keys and field order in evidence.
      JSON.parse(text);
      let depth = 0;
      const line = () => "\n" + "  ".repeat(depth);
      const json = text.replace(/"(?:[^"\\]|\\.)*"|[{}[\],:]|\s+/g, (token) => {
        if (token.startsWith('"')) return token;
        if (token === ":") return ": ";
        if (token === ",") return token + line();
        if (token === "[" || token === "{") {
          if (++depth > 64) throw new RangeError();
          return token + line();
        }
        if (token === "]" || token === "}") {
          depth--;
          return line() + token;
        }
        return "";
      });
      return <Plain text={json} />;
    } catch {
      return null;
    }
  }
  if (type === "csv" || type === "tsv") {
    const { data, errors } = Papa.parse(text, {
      delimiter: type === "csv" ? "," : "\t",
      skipEmptyLines: true,
    });
    if (!errors.length && data.length && data.every((row) => row.length <= 128))
      return <Rows rows={data} />;
  }
  return null;
}

function Actions({ f, route, act, children }) {
  return (
    <div className="row file-actions">
      <button
        onClick={() =>
          act(() => download(route, request(f), f.name.split("/").pop()))
        }
      >
        Download
      </button>
      {children}
      {f.discarded > 0 && <small>Earlier output discarded</small>}
    </div>
  );
}

function Document(props) {
  const { f } = props;
  const file = useFile(f);
  const [source, toggle] = useState(false);
  const type = ext(f);
  const formatted = useMemo(() => format(file?.text, type), [file, type]);
  return (
    <>
      <Actions {...props}>
        {formatted && (
          <button onClick={() => toggle(!source)}>
            {source ? "Show formatted" : "Show source"}
          </button>
        )}
      </Actions>
      {!file ? (
        <small>Loading…</small>
      ) : file.error ? (
        <small>{file.error}</small>
      ) : source || !formatted ? (
        <Plain text={file.text} />
      ) : (
        <ReportBoundary text={file.text}>{formatted}</ReportBoundary>
      )}
    </>
  );
}

// A pasted run URL can load a new document. Keep only the selected image's
// reference in this tab and fetch its bytes from the controller when needed.
export function useComparison() {
  const key = "flowfield:comparison";
  const [selected, select] = useState(() => {
    try {
      const f = JSON.parse(sessionStorage.getItem(key));
      return ["scope", "id", "step", "name", "hash", "title"].every(
        (k) => typeof f?.[k] === "string",
      )
        ? f
        : null;
    } catch {
      return null;
    }
  });
  function change(file) {
    select(file);
    try {
      if (file) {
        const { scope, id, step, name, hash, title } = file;
        sessionStorage.setItem(
          key,
          JSON.stringify({ scope, id, step, name, hash, title }),
        );
      } else sessionStorage.removeItem(key);
    } catch {
      // Private browsing can restrict storage. In-app comparisons still work.
    }
  }
  return [selected, change];
}

function ImagePair({ first, second }) {
  const differentRuns = first.id !== second.id;
  return (
    <div className="image-pair">
      {[first, second].map((item, i) => (
        <figure key={i}>
          <figcaption>
            {differentRuns && (
              <>
                {item.title} · {item.id.slice(0, 8)} ·{" "}
              </>
            )}
            {first.step !== second.step && item.step + " / "}
            {label(item)}
          </figcaption>
          <Media f={item} />
        </figure>
      ))}
    </div>
  );
}

function Output({ first, choose, paired, ...props }) {
  const { f, route } = props;
  const [open, setOpen] = useState(false);
  const mime = media.get(ext(f));
  const image = mime?.startsWith("image/") && f.bytes <= maxDownload;
  const current = first && same(first, f);
  const comparing = first && image && !current;
  const disclosure = useRef(null);
  return (
    <details
      className="file"
      name={image ? "output-image" : undefined}
      ref={disclosure}
      onToggle={(e) => {
        const expanded = e.currentTarget.open;
        setOpen(expanded);
        if (image) paired(f, expanded);
      }}
    >
      <summary>
        {label(f)}
        {!route.step && <small>{f.step}</small>}
      </summary>
      {open && (
        <section>
          {f.bytes > maxDownload ? (
            <p>
              Over 32 MiB. Use <code>flowfield export</code> to save this file.
            </p>
          ) : !mime ? (
            <Document {...props} />
          ) : (
            <>
              <Actions {...props}>
                {image &&
                  (!first ? (
                    <button
                      onClick={() => {
                        disclosure.current.open = false;
                        choose(f);
                      }}
                    >
                      Compare with…
                    </button>
                  ) : (
                    <button onClick={() => choose(null)}>
                      {current ? "Cancel comparison" : "End comparison"}
                    </button>
                  ))}
              </Actions>
              {comparing ? (
                <ImagePair first={first} second={f} />
              ) : (
                <Media f={f} />
              )}
            </>
          )}
        </section>
      )}
    </details>
  );
}

export function Outputs({ route, data, act, comparison, setComparison }) {
  const [opened, setOpened] = useState(null);
  const prompt = useRef(null);
  const first = comparison?.scope === route.scope ? comparison : null;
  const files = data.files.rows.map((f) => ({
    ...f,
    id: route.id,
    scope: route.scope,
    title: data.row.title,
  }));
  const showingPair =
    first &&
    opened &&
    !same(first, opened) &&
    files.some((f) => same(f, opened));
  function paired(f, expanded) {
    setOpened((prev) => (expanded ? f : prev && same(prev, f) ? null : prev));
  }
  function choose(f) {
    setComparison(f);
    if (f) {
      setOpened(null);
      requestAnimationFrame(() => prompt.current?.focus());
    }
  }
  if (!data.files.total) return null;
  return (
    <section className="outputs">
      <h2>{route.step ? "Files and logs" : "Outputs"}</h2>
      {first && !showingPair && (
        <div className="row compare-prompt" ref={prompt} tabIndex={-1}>
          <span role="status">
            Open another image to compare with <strong>{label(first)}</strong>.
          </span>
          <button onClick={() => choose(null)}>Cancel</button>
        </div>
      )}
      {files.map((f) => (
        <Output
          key={JSON.stringify([f.scope, f.id, f.step, f.name, f.hash])}
          {...{ f, route, act, first, choose, paired }}
        />
      ))}
      <Pager route={route} field="files" data={data.files} name="Outputs" />
    </section>
  );
}
