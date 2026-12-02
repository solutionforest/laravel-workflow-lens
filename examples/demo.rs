//! Standalone demo with seeded in-memory runs, to try the UI without a Laravel Rust app:
//! `cargo run --no-default-features --example demo` then open http://127.0.0.1:8088/workflows
//! Actions work against the in-memory data. Settings are kept in memory too.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use workflow_horizon::source::{BoxFuture, RunDetail, SourceResult};
use workflow_horizon::*;

struct Demo(Mutex<Vec<RunRow>>);

fn run(id: &str, wf: &str, status: &str, error: Option<&str>, waiting: &[&str]) -> RunRow {
    RunRow {
        id: id.into(),
        workflow: wf.into(),
        status: status.into(),
        error: error.map(Into::into),
        wake_at: None,
        created_at: "2026-12-02T03:10:00Z".into(),
        finished_at: (status == "completed").then(|| "2026-12-02T03:10:04Z".into()),
        waiting_for: waiting.iter().map(|s| s.to_string()).collect(),
    }
}

impl Source for Demo {
    fn runs(&self, q: RunQuery) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        let out = self
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|r| q.status.as_ref().is_none_or(|s| &r.status == s))
            .filter(|r| q.workflow.as_ref().is_none_or(|w| &r.workflow == w))
            .take(q.limit)
            .cloned()
            .collect();
        Box::pin(async move { Ok(out) })
    }
    fn run(&self, id: &str) -> BoxFuture<'_, SourceResult<Option<RunDetail>>> {
        let found = self.0.lock().unwrap().iter().find(|r| r.id == id).cloned();
        let out = found.map(|r| {
            let step = |kind: &str, name: &str, status: &str, tries, error: Option<&str>| StepRow {
                kind: kind.into(),
                name: name.into(),
                status: status.into(),
                tries,
                output: (status == "completed").then(|| "{\"ok\":true}".into()),
                error: error.map(Into::into),
                wake_at: None,
            };
            let steps = match r.status.as_str() {
                "failed" => vec![
                    step("step", "reserve_stock", "completed", 1, None),
                    step("step", "charge_card", "failed", 3, r.error.as_deref()),
                ],
                "waiting" => vec![
                    step("step", "send_request", "completed", 1, None),
                    step("wait", "approve", "pending", 0, None),
                ],
                _ => vec![
                    step("step", "reserve_stock", "completed", 1, None),
                    step("step", "charge_card", "completed", 1, None),
                ],
            };
            (r, steps)
        });
        Box::pin(async move { Ok(out) })
    }
    fn overdue(&self) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        let out = self
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.status == "pending")
            .cloned()
            .collect();
        Box::pin(async move { Ok(out) })
    }
    fn cancel(&self, id: &str, reason: &str) -> BoxFuture<'_, SourceResult<bool>> {
        let mut runs = self.0.lock().unwrap();
        let hit = runs
            .iter_mut()
            .find(|r| r.id == id && ["pending", "running", "waiting"].contains(&r.status.as_str()));
        let ok = hit.is_some();
        if let Some(r) = hit {
            r.status = "cancelled".into();
            r.error = Some(reason.into());
            r.waiting_for.clear();
        }
        Box::pin(async move { Ok(ok) })
    }
    fn retry(&self, id: &str) -> BoxFuture<'_, SourceResult<bool>> {
        let mut runs = self.0.lock().unwrap();
        let hit = runs.iter_mut().find(|r| r.id == id && r.status == "failed");
        let ok = hit.is_some();
        if let Some(r) = hit {
            r.status = "pending".into();
            r.error = None;
        }
        Box::pin(async move { Ok(ok) })
    }
    fn resume(&self, token: &str, _json: &str) -> BoxFuture<'_, SourceResult<bool>> {
        let mut runs = self.0.lock().unwrap();
        let hit = runs
            .iter_mut()
            .find(|r| r.waiting_for.iter().any(|t| t == token));
        let ok = hit.is_some();
        if let Some(r) = hit {
            r.status = "completed".into();
            r.waiting_for.clear();
        }
        Box::pin(async move { Ok(ok) })
    }
}

fn decode(text: &str) -> String {
    let text = text.replace('+', " ");
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(&text[i + 1..i + 3], 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn pairs(text: &str) -> BTreeMap<String, String> {
    text.split('&')
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (decode(k), decode(v)))
        .collect()
}

async fn handler(
    State(panel): State<Arc<Panel>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    req: Request,
) -> Response {
    let (parts, body) = req.into_parts();
    let body: Bytes = axum::body::to_bytes(body, 1 << 20)
        .await
        .unwrap_or_default();
    let path = parts.uri.path().strip_prefix("/workflows").unwrap_or("/");
    let resp = panel
        .handle(Req {
            method: parts.method.to_string(),
            path: if path.is_empty() {
                "/".into()
            } else {
                path.into()
            },
            query: pairs(parts.uri.query().unwrap_or("")),
            form: pairs(&String::from_utf8_lossy(&body)),
            ip: addr.ip(),
            htmx: headers.contains_key("hx-request"),
        })
        .await;
    (
        StatusCode::from_u16(resp.status).unwrap(),
        [(header::CONTENT_TYPE, resp.content_type)],
        resp.body,
    )
        .into_response()
}

#[tokio::main]
async fn main() {
    let runs = vec![
        run(
            "0193f0a1-aaaa-7000-8000-000000000001",
            "order.fulfil",
            "completed",
            None,
            &[],
        ),
        run(
            "0193f0a1-aaaa-7000-8000-000000000002",
            "order.fulfil",
            "failed",
            Some("card declined: insufficient funds"),
            &[],
        ),
        run(
            "0193f0a1-aaaa-7000-8000-000000000003",
            "expense.approval",
            "waiting",
            None,
            &["expense.7.approve"],
        ),
        run(
            "0193f0a1-aaaa-7000-8000-000000000004",
            "email.drip",
            "waiting",
            None,
            &["drip.42.reply"],
        ),
        run(
            "0193f0a1-aaaa-7000-8000-000000000005",
            "order.fulfil",
            "failed",
            Some("warehouse timeout"),
            &[],
        ),
        run(
            "0193f0a1-aaaa-7000-8000-000000000006",
            "email.drip",
            "completed",
            None,
            &[],
        ),
    ];
    let readonly = std::env::var("DEMO_READ_ONLY").is_ok();
    let store = MemorySettings::default();
    store
        .save(&Settings {
            read_only: readonly,
            ..Settings::default()
        })
        .unwrap();
    let panel = Arc::new(Panel::new(
        "/workflows",
        "workflow_runs",
        "workflow_steps",
        Arc::new(Demo(Mutex::new(runs))),
        Box::new(store),
    ));
    let app = Router::new().fallback(handler).with_state(panel);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:8088")
        .await
        .unwrap();
    println!("http://127.0.0.1:8088/workflows");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    .unwrap();
}
