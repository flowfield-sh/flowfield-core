//! One loopback listener per home. Browsers exchange a short-lived, single-use
//! ticket for a session with fewer operations than the local CLI.
use crate::{
    client::Endpoint,
    control::{self, Action, Request},
    model::*,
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
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

struct Server {
    home: PathBuf,
    ep: Endpoint,
    browser: String,
    tickets: Mutex<HashMap<String, Instant>>,
    shutdown: Arc<tokio::sync::Notify>,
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
                self.shutdown.notify_one();
                json!(true)
            }
            Action::Ticket => {
                let mut tickets = self.tickets.lock().unwrap();
                tickets.retain(|_, t| t.elapsed() < Duration::from_secs(600));
                ensure!(tickets.len() < 256, "too many outstanding dashboard links");
                let key = id();
                tickets.insert(key.clone(), Instant::now());
                json!(key)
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
async fn login(State(s): State<Arc<Server>>, Json(ticket): Json<String>) -> Response {
    if s.tickets
        .lock()
        .unwrap()
        .remove(&ticket)
        .is_some_and(|t| t.elapsed() < Duration::from_secs(600))
    {
        Json(s.browser.clone()).into_response()
    } else {
        error(
            StatusCode::UNAUTHORIZED,
            "Open a fresh link from flowfield dashboard",
        )
    }
}
async fn api(State(s): State<Arc<Server>>, headers: HeaderMap, Json(q): Json<Request>) -> Response {
    let key = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .unwrap_or_default();
    if key != s.ep.secret && !(key == s.browser && q.action.browser()) {
        return error(
            StatusCode::UNAUTHORIZED,
            "Open a fresh link from flowfield dashboard",
        );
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
    h.insert(header::CONTENT_SECURITY_POLICY,"default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'".parse().unwrap());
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
            ep: Endpoint { port, secret: id() },
            browser: id(),
            tickets: Mutex::new(HashMap::new()),
            shutdown: shutdown.clone(),
        });
        let app = Router::new()
            .route(
                "/",
                get(|| async { axum::response::Html(include_str!("admin.html")) }),
            )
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
            .route("/login", post(login))
            .route("/api", post(api))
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
