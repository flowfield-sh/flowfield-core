//! One local service per home. Dashboard links open directly on loopback.
use crate::{
    client::Endpoint,
    control::{self, Action, Request},
    store::*,
};
use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

struct Server {
    home: PathBuf,
    ep: Endpoint,
    shutdown: Arc<tokio::sync::Notify>,
    stopped: std::sync::atomic::AtomicBool,
    cache: crate::panel::Cache,
}
fn error(code: StatusCode, message: &str) -> Response {
    (code, Json(json!({"error":message}))).into_response()
}
fn file_response(data: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::CONTENT_DISPOSITION, "attachment"),
        ],
        data,
    )
        .into_response()
}
impl Server {
    fn handle(&self, q: Request) -> Result<Response> {
        let home = control::project(&self.home, q.project.as_deref())?;
        let v = match q.action {
            Action::Status => {
                json!({"running":true,"version":env!("CARGO_PKG_VERSION"),"pid":std::process::id(),"url":format!("http://127.0.0.1:{}/",self.ep.port)})
            }
            Action::Shutdown => {
                self.stopped
                    .store(true, std::sync::atomic::Ordering::Release);
                self.shutdown.notify_one();
                json!(true)
            }
            Action::Download { id, step, file } => {
                let p = control::output(&home, &id, &step, &file)?;
                ensure!(
                    p.metadata()?.len() <= 32 * 1024 * 1024,
                    "use flowfield export for files over 32 MiB"
                );
                let data = fs::read(&p)?;
                let r = load(&home, &id)?;
                ensure!(
                    r.results
                        .get(&step)
                        .and_then(|o| o.files.get(&file))
                        .is_some_and(|f| f.hash == blake3::hash(&data).to_hex().as_str()),
                    "file changed during download"
                );
                return Ok(file_response(data));
            }
            Action::Report { id } => {
                return Ok(file_response(
                    crate::report::brief(&load(&home, &id)?).into_bytes(),
                ));
            }
            other => other.execute(&home)?,
        };
        Ok(Json(v).into_response())
    }
}
async fn panel(State(s): State<Arc<Server>>, Json(q): Json<crate::panel::Query>) -> Response {
    match tokio::task::spawn_blocking(move || s.cache.query(&s.home, q)).await {
        Ok(Ok(page)) => Json(page).into_response(),
        Ok(Err(e)) => error(StatusCode::CONFLICT, &format!("{e:#}")),
        Err(_) => error(StatusCode::INTERNAL_SERVER_ERROR, "Page unavailable"),
    }
}

// Compare data_version on the same connection across polls. Every committed
// write, including one from a detached supervisor, invalidates the view.
async fn changes(State(s): State<Arc<Server>>) -> Response {
    use axum::response::{
        Sse,
        sse::{Event, KeepAlive},
    };
    let Ok(db) = crate::db::open(&s.home) else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, "Database unavailable");
    };
    let stream = futures_util::stream::unfold((s, db, None), |(s, db, last)| async move {
        loop {
            if s.stopped.load(std::sync::atomic::Ordering::Acquire) {
                return None;
            }
            let stamp: i64 = db
                .pragma_query_value(None, "data_version", |row| row.get(0))
                .ok()?;
            if last != Some(stamp) {
                return Some((
                    Ok::<_, std::convert::Infallible>(
                        Event::default()
                            .data("changed")
                            .retry(std::time::Duration::from_secs(1)),
                    ),
                    (s, db, Some(stamp)),
                ));
            }
            tokio::time::sleep(std::time::Duration::from_millis(180)).await;
        }
    });
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

async fn api(State(s): State<Arc<Server>>, headers: HeaderMap, Json(q): Json<Request>) -> Response {
    // Web pages only use dashboard operations. Other commands belong to the CLI.
    if (headers.contains_key(header::ORIGIN) || headers.contains_key("sec-fetch-mode"))
        && !q.action.browser()
    {
        return error(StatusCode::FORBIDDEN, "Use the CLI for this operation");
    }
    match tokio::task::spawn_blocking(move || s.handle(q)).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => error(StatusCode::CONFLICT, &format!("{e:#}")),
        Err(_) => error(StatusCode::INTERNAL_SERVER_ERROR, "Request failed"),
    }
}
async fn guard(
    State(s): State<Arc<Server>>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let authority = format!("127.0.0.1:{}", s.ep.port);
    let headers = req.headers();
    if headers
        .get(header::HOST)
        .is_none_or(|v| v != authority.as_str())
        || headers
            .get(header::ORIGIN)
            .is_some_and(|v| v != format!("http://{authority}").as_str())
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut r = next.run(req).await;
    let h = r.headers_mut();
    h.insert(header::CONTENT_SECURITY_POLICY,"default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; media-src blob:; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'".parse().unwrap());
    h.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    h.insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
    h.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    r
}
pub fn serve(root: &Path, port: u16) -> Result<()> {
    let _owner = lock(&root.join("locks/service"))?.context("service already running")?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    rt.block_on(async {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
        let port = listener.local_addr()?.port();
        let shutdown = Arc::new(tokio::sync::Notify::new());
        let s = Arc::new(Server {
            home: root.into(),
            ep: Endpoint { port },
            shutdown: shutdown.clone(),
            cache: crate::panel::Cache::new(root)?,
            stopped: false.into(),
        });
        let panel_page = get(|| async { axum::response::Html(include_str!("admin.html")) });
        let mut pages = Router::new();
        for route in [
            "/inbox",
            "/runs",
            "/runs/{run}",
            "/runs/{run}/steps/{step}",
            "/recipes",
            "/recipes/{source}/{name}/{revision}",
            "/recipes/{source}/{name}/{revision}/steps/{step}",
            "/workstreams",
            "/workstreams/{name}",
            "/usage",
        ] {
            pages = pages.route(route, panel_page.clone());
        }
        let app = Router::new()
            .route("/", panel_page)
            .nest("/projects/{project}", pages.clone())
            .nest("/default", pages.clone())
            .merge(pages)
            .route(
                "/mark.svg",
                get(|| async {
                    (
                        [(header::CONTENT_TYPE, "image/svg+xml")],
                        include_str!("../../web/public/assets/flowfield.svg"),
                    )
                }),
            )
            .route(
                "/admin.css",
                get(|| async {
                    (
                        [(header::CONTENT_TYPE, "text/css")],
                        crate::report::theme() + include_str!("admin.css"),
                    )
                }),
            )
            .route(
                "/admin.js",
                get(|| async {
                    (
                        [(header::CONTENT_TYPE, "text/javascript")],
                        include_str!("admin.js"),
                    )
                }),
            )
            .route("/api", post(api))
            .route("/panel", post(panel))
            .route("/changes", get(changes))
            .layer(DefaultBodyLimit::max(128 * 1024))
            .layer(axum::middleware::from_fn_with_state(s.clone(), guard))
            .with_state(s.clone());
        save(&root.join("service.json"), &s.ep)?;
        println!("Listening on http://127.0.0.1:{port}/");
        let result = axum::serve(listener, app)
            .with_graceful_shutdown(async move { shutdown.notified().await })
            .await;
        fs::remove_file(root.join("service.json"))?;
        result?;
        Ok(())
    })
}
