import React, { useState, useEffect, useMemo } from "react";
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

function Media({ f, thumbnail = false }) {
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
    return (
      <img
        {...props}
        className={thumbnail ? "thumbnail" : "evidence-image"}
        alt={label(f)}
      />
    );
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
function Document({ f }) {
  const file = useFile(f);
  const [source, toggle] = useState(false);
  const type = ext(f);
  const formatted = useMemo(() => format(file?.text, type), [file, type]);
  if (!file) return <small>Loading…</small>;
  if (file.error) return <small>{file.error}</small>;
  if (!formatted) return <Plain text={file.text} />;
  return (
    <>
      <button onClick={() => toggle(!source)}>
        {source ? "Show formatted" : "Show source"}
      </button>
      {source ? (
        <Plain text={file.text} />
      ) : (
        <ReportBoundary text={file.text}>{formatted}</ReportBoundary>
      )}
    </>
  );
}

function ImagePair({ f, baseline, setBaseline }) {
  const compare = baseline && !same(baseline, f);
  return (
    <>
      {!baseline && (
        <button onClick={() => setBaseline(f)}>Use as baseline</button>
      )}
      <div className="pair">
        {(compare ? [baseline, f] : [f]).map((item, i) => (
          <figure key={JSON.stringify(item)}>
            <figcaption>
              {compare && (i ? "Current · " : "Baseline · ")}
              {item.id.slice(0, 8)} · {item.step} / {label(item)}
            </figcaption>
            <Media f={item} />
          </figure>
        ))}
      </div>
    </>
  );
}

function Output({ f, route, act, baseline, setBaseline }) {
  const [open, setOpen] = useState(false);
  const mime = media.get(ext(f));
  return (
    <details className="file" onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>
        {route.step ? "" : f.step + " / "}
        {label(f)}
      </summary>
      {open && (
        <section>
          <div className="row">
            {f.bytes <= maxDownload && (
              <button
                onClick={() =>
                  act(() =>
                    download(route, request(f), f.name.split("/").pop()),
                  )
                }
              >
                Download
              </button>
            )}
            <small>{fmt(f.bytes)} bytes</small>
            {f.discarded > 0 && (
              <small>{fmt(f.discarded)} earlier bytes discarded</small>
            )}
            <code>{f.hash}</code>
          </div>
          {f.bytes > maxDownload ? (
            <p>
              Over 32 MiB. Use <code>flowfield export</code> to save this file.
            </p>
          ) : mime?.startsWith("image/") ? (
            <ImagePair f={f} baseline={baseline} setBaseline={setBaseline} />
          ) : mime ? (
            <Media f={f} />
          ) : (
            <Document f={f} />
          )}
        </section>
      )}
    </details>
  );
}

function Gallery({ images }) {
  const [open, show] = useState(false);
  const [page, set] = useState(0);
  const total = Math.ceil(images.length / 6);
  const start = Math.min(page, total - 1) * 6;
  return (
    <details onToggle={(e) => show(e.currentTarget.open)}>
      <summary>Image gallery ({images.length})</summary>
      {open && (
        <>
          <Pages page={start / 6} set={set} total={total} />
          <div className="gallery">
            {images.slice(start, start + 6).map((f) => (
              <button
                key={JSON.stringify(f)}
                onClick={(e) => {
                  const files = e.currentTarget
                    .closest("section")
                    .querySelectorAll("details.file");
                  const target = files[f.index];
                  target.open = true;
                  target.querySelector("summary").focus();
                  target.scrollIntoView({ block: "start" });
                }}
              >
                <Media f={f} thumbnail />
                <span>
                  {f.step} / {label(f)}
                </span>
              </button>
            ))}
          </div>
        </>
      )}
    </details>
  );
}
export function Outputs({ route, data, act, baseline, setBaseline }) {
  if (!data.files.total) return null;
  const files = data.files.rows.map((f, index) => ({
    ...f,
    id: route.id,
    scope: route.scope,
    index,
  }));
  const images = files.filter(
    (f) => media.get(ext(f))?.startsWith("image/") && f.bytes <= maxDownload,
  );
  const selected = baseline?.scope === route.scope ? baseline : null;
  return (
    <section>
      <h2>{route.step ? "Files and logs" : "Outputs"}</h2>
      {selected && (
        <div className="row">
          <small>
            Baseline · {selected.id.slice(0, 8)} · {selected.step} /{" "}
            {label(selected)}
          </small>
          <button onClick={() => setBaseline(null)}>Clear baseline</button>
        </div>
      )}
      {images.length > 1 && <Gallery images={images} />}
      {files.map((f) => (
        <Output
          key={JSON.stringify(f)}
          f={f}
          route={route}
          act={act}
          baseline={selected}
          setBaseline={setBaseline}
        />
      ))}
      <Pager route={route} field="files" data={data.files} name="Outputs" />
    </section>
  );
}
