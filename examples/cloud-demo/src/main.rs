//! Interactive, security-hardened public demo of Workflow Lens designed for Laravel Cloud.
//!
//! Runs as a single Rust binary:
//! - `/` serves an easy-to-understand interactive playground inspired by Laravel Cloud Rust demos
//! - `/workflows` mounts Workflow Lens in immutable read-only mode (`ReadOnlySettings`)
//! - `/demo/*` exposes fixed-payload, CSRF-guarded, rate-limited workflow triggers and safe recovery
//! - When `DEMO_EMBEDDED_WORKER=true` (default), `serve` supervises a local `queue:work` child so
//!   one Laravel Cloud web dyno runs the entire demo end-to-end.

mod guard;
mod workflows;

use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::LazyLock;
use std::time::Instant;

use laravel::Application;
use laravel::db::{self, col};
use laravel::http::{HeaderValue, Json, Middleware, Next, StatusCode};
use laravel::prelude::*;
use laravel::view::Html;
use serde_json::{Value, json};
use workflow_lens::{AlertSettings, ReadOnlySettings, Settings};

use crate::guard::{GLOBAL_PER_MINUTE, PER_IP_PER_MINUTE, RateLimiter, is_same_origin};

static STARTED_AT: LazyLock<Instant> = LazyLock::new(Instant::now);
static LIMITER: LazyLock<RateLimiter> =
    LazyLock::new(|| RateLimiter::new(PER_IP_PER_MINUTE, GLOBAL_PER_MINUTE));

/// Immutable Workflow Lens settings for a public Laravel Cloud sandbox:
/// - Dashboard enabled & publicly readable (no IP restriction, read-only)
/// - Read-only locked ON: no destructive actions (`/retry`, `/cancel`, `/resume`, `/recover`)
/// - Alerts permanently OFF: zero outbound HTTP (no SSRF) and zero email sending (no spam relay)
/// - Prometheus enabled read-only at `/workflows/metrics` for visitors to inspect
fn demo_settings() -> Settings {
    Settings {
        enabled: true,
        read_only: true,
        prometheus: true,
        alerts: AlertSettings::default(),
        rules: Vec::new(),
    }
}

/// Global security response headers applied to every route.
struct SecurityHeaders;

impl Middleware for SecurityHeaders {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let mut response = next.run(request).await;
        let headers = response.headers_mut();
        headers.insert(
            "x-content-type-options",
            HeaderValue::from_static("nosniff"),
        );
        headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
        headers.insert("referrer-policy", HeaderValue::from_static("same-origin"));
        headers.insert(
            "permissions-policy",
            HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
        );
        Ok(response)
    }
}

async fn landing() -> Html {
    Html::raw(include_str!("landing.html"))
}

async fn health() -> Json<Value> {
    Json(json!({ "ok": true, "app": "workflow-lens-cloud-demo" }))
}

async fn api_stats() -> laravel::Result<Response> {
    let uptime = format_uptime(STARTED_AT.elapsed().as_secs());
    let rows: Vec<(String, String, String)> = db::table("workflow_runs")
        .select(["id", "workflow", "status"])
        .order_by(col("id").desc())
        .limit(200)
        .get()
        .await?;

    let mut completed = 0_usize;
    let mut waiting = 0_usize;
    let mut failed = 0_usize;
    for (_, _, status) in &rows {
        match status.as_str() {
            "completed" => completed += 1,
            "waiting" => waiting += 1,
            "failed" => failed += 1,
            _ => {}
        }
    }
    let recent: Vec<Value> = rows
        .iter()
        .take(6)
        .map(|(id, workflow, status)| json!({ "id": id, "workflow": workflow, "status": status }))
        .collect();

    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let runtime = format!(
        "laravel-rust 0.1.4 · workflow-lens {} · {}-{} · {} CPU {} · read-only public sandbox",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::ARCH,
        std::env::consts::OS,
        cores,
        if cores == 1 { "core" } else { "cores" }
    );

    let mut response = Json(json!({
        "uptime": uptime,
        "total_runs": rows.len(),
        "memory": current_rss_mb(),
        "binary_size": binary_size_mb(),
        "runtime": runtime,
        "counts": {
            "completed": completed,
            "waiting": waiting,
            "failed": failed
        },
        "recent": recent
    }))
    .into_response();
    response
        .headers_mut()
        .insert("cache-control", HeaderValue::from_static("no-store"));
    Ok(response)
}

fn guard_demo_post(request: &Request) -> Option<Response> {
    let same_origin = is_same_origin(
        request.header("x-demo-request"),
        request.header("origin"),
        request.header("host"),
    );
    if !same_origin {
        return Some(json_response(
            StatusCode::FORBIDDEN,
            json!({ "message": "Forbidden: missing same-origin demo header." }),
        ));
    }
    if let Err(wait) = LIMITER.check(request.ip(), Instant::now()) {
        let mut resp = json_response(
            StatusCode::TOO_MANY_REQUESTS,
            json!({ "message": format!("Rate limit reached. Try again in {wait}s.") }),
        );
        if let Ok(val) = HeaderValue::from_str(&wait.to_string()) {
            resp.headers_mut().insert("retry-after", val);
        }
        return Some(resp);
    }
    None
}

fn json_response(status: StatusCode, body: Value) -> Response {
    let mut resp = (status, Json(body)).into_response();
    resp.headers_mut()
        .insert("cache-control", HeaderValue::from_static("no-store"));
    resp
}

async fn demo_trigger(request: Request) -> laravel::Result<Response> {
    if let Some(blocked) = guard_demo_post(&request) {
        return Ok(blocked);
    }
    let scenario = request
        .path()
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_owned();
    if !workflows::ensure_capacity().await? {
        return Ok(json_response(
            StatusCode::TOO_MANY_REQUESTS,
            json!({ "message": "Demo queue is busy right now. Please wait a few seconds." }),
        ));
    }
    let message = match scenario.as_str() {
        "showcase" => {
            let ids = workflows::seed_showcase().await?;
            format!(
                "Seeded {} workflows + 5-minute metric snapshots. Open Workflow Lens to explore every screen!",
                ids.len()
            )
        }
        "onboard" => {
            let id = workflows::trigger_onboard().await?;
            format!(
                "Started multi-step user.onboard (…{}). Click it below to watch the live Gantt timeline!",
                short_id(&id)
            )
        }
        "approval" => {
            let id = workflows::trigger_approval().await?;
            format!(
                "Started expense.approval (…{}). Check Paused → Waiting for token, or click Approve latest wait.",
                short_id(&id)
            )
        }
        "failure" => {
            let id = workflows::trigger_failure().await?;
            format!(
                "Started flaky order.fulfil (…{}). Check Failures to see grouped errors, or click Retry latest failure.",
                short_id(&id)
            )
        }
        "sleep" => {
            let id = workflows::trigger_sleep().await?;
            format!(
                "Started email.drip (…{}) with a 2-day sleep. Check Paused → Sleeping for the live countdown.",
                short_id(&id)
            )
        }
        _ => {
            return Ok(json_response(
                StatusCode::BAD_REQUEST,
                json!({ "message": "Unknown demo scenario." }),
            ));
        }
    };
    Ok(json_response(StatusCode::OK, json!({ "message": message })))
}

async fn demo_approve(request: Request) -> laravel::Result<Response> {
    if let Some(blocked) = guard_demo_post(&request) {
        return Ok(blocked);
    }
    match workflows::approve_latest_wait().await? {
        Some(token) => Ok(json_response(
            StatusCode::OK,
            json!({ "message": format!("Approved token `{token}` with `true`. Worker is completing the run.") }),
        )),
        None => Ok(json_response(
            StatusCode::OK,
            json!({ "message": "No waiting approval run found. Click \"Approval wait\" first." }),
        )),
    }
}

async fn demo_retry_failed(request: Request) -> laravel::Result<Response> {
    if let Some(blocked) = guard_demo_post(&request) {
        return Ok(blocked);
    }
    match workflows::retry_latest_failure().await? {
        Some(id) => Ok(json_response(
            StatusCode::OK,
            json!({ "message": format!("Retried & re-queued order.fulfil (…{}). Watch it complete!", short_id(&id)) }),
        )),
        None => Ok(json_response(
            StatusCode::OK,
            json!({ "message": "No failed order.fulfil run found. Click \"Payment failure\" first." }),
        )),
    }
}

fn short_id(id: &str) -> &str {
    let start = id.len().saturating_sub(8);
    &id[start..]
}

fn format_uptime(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}h {m:02}m {s:02}s")
    } else if m > 0 {
        format!("{m}m {s:02}s")
    } else {
        format!("{s}s")
    }
}

fn current_rss_mb() -> String {
    #[cfg(target_os = "linux")]
    {
        if let Ok(statm) = std::fs::read_to_string("/proc/self/statm")
            && let Some(pages) = statm
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse::<u64>().ok())
        {
            let mb = (pages * 4096) as f64 / (1024.0 * 1024.0);
            return format!("{mb:.1} MB");
        }
    }
    "n/a".into()
}

fn binary_size_mb() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| std::fs::metadata(p).ok())
        .map_or_else(
            || "n/a".into(),
            |m| format!("{:.1} MB", m.len() as f64 / (1024.0 * 1024.0)),
        )
}

/// Keeps the optional embedded `queue:work` child process tidy on exit when running as one dyno.
struct EmbeddedWorker(Option<Child>);

impl EmbeddedWorker {
    fn is_enabled() -> bool {
        let from_env = std::env::var("DEMO_EMBEDDED_WORKER").ok().or_else(|| {
            let content = std::fs::read_to_string(".env").ok()?;
            content.lines().find_map(|line| {
                let trimmed = line.trim();
                let val = trimmed.strip_prefix("DEMO_EMBEDDED_WORKER=")?;
                Some(val.trim().trim_matches('"').trim_matches('\'').to_string())
            })
        });
        from_env.is_some_and(|v| matches!(v.as_str(), "1" | "true" | "TRUE" | "yes"))
    }

    fn maybe_spawn() -> Self {
        let is_serve = std::env::args().nth(1).as_deref() == Some("serve");
        if !is_serve || !Self::is_enabled() {
            return Self(None);
        }
        let child = std::env::current_exe().ok().and_then(|exe| {
            Command::new(exe)
                .args(["queue:work", "--sleep=1", "--concurrency=4"])
                .env("DEMO_EMBEDDED_WORKER", "false")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok()
        });
        Self(child)
    }
}

impl Drop for EmbeddedWorker {
    fn drop(&mut self) {
        if let Some(child) = self.0.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn configure() -> laravel::foundation::ApplicationBuilder {
    Application::configure()
        .with_events(|events, _| workflow_lens::history::listen(events))
        .with_schedule(|schedule, _| {
            schedule
                .command("workflow:recover")
                .every_minute()
                .on_success(workflow_lens::audit::record_recover);
            schedule
                .call(|| async { workflow_lens::metrics::snapshot().await.map(|_| ()) })
                .every_five_minutes();
            schedule.command("workflow:prune").hourly();
        })
        .with_migrations(laravel::db::migrations!("database/migrations"))
        .with_middleware(|middleware, _| {
            // Trust Laravel Cloud / container internal proxy ranges so rate limiting sees real visitor IPs.
            middleware.trust_proxies([
                "10.0.0.0/8",
                "172.16.0.0/12",
                "192.168.0.0/16",
                "127.0.0.1/32",
            ]);
            middleware.append(SecurityHeaders);
        })
        .with_routing(|routing, _| {
            routing.routes(|route| {
                route.get("/", landing);
                route.get("/health", health);
                route.get("/api/stats", api_stats);
                route.post("/demo/trigger/{scenario}", demo_trigger);
                route.post("/demo/approve", demo_approve);
                route.post("/demo/retry-failed", demo_retry_failed);
                workflow_lens::mount_with_store(
                    route,
                    workflow_lens::Config::default(),
                    Box::new(ReadOnlySettings(demo_settings())),
                );
            });
        })
}

fn main() -> ExitCode {
    let _ = *STARTED_AT;
    let _worker = EmbeddedWorker::maybe_spawn();
    configure().run()
}

#[cfg(test)]
mod tests {
    use super::*;
    use laravel::config::database::ConnectionConfig;
    use laravel::testing::MakesHttpRequests;

    mod workflow_schema {
        laravel::workflow::tables!();
    }

    async fn test_app() -> laravel::Result<Application> {
        let app = configure()
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_env("WORKFLOW_STORE", "database")
            .with_env("QUEUE_CONNECTION", "sync")
            .with_config(|config, _| {
                config.database.default = "primary".into();
                config
                    .database
                    .connections
                    .insert("primary".into(), ConnectionConfig::new("sqlite::memory:"));
            })
            .create();
        app.scope(async || {
            let conn = db::default_connection()?;
            conn.transaction(async |tx| workflow_schema::migrate(tx).await)
                .await?;
            workflow_lens::history::migrate(&conn).await?;
            workflow_lens::audit::migrate(&conn).await?;
            workflow_lens::metrics::migrate(&conn).await?;
            Ok::<(), laravel::Error>(())
        })
        .await?;
        Ok(app)
    }

    #[tokio::test]
    async fn public_sandbox_enforces_security_headers_csrf_and_immutable_settings()
    -> laravel::Result<()> {
        let app = test_app().await?;

        // Landing & health return 200 with strict security headers.
        let home = app.get("/").await;
        home.assert_ok();
        assert_eq!(home.header("x-content-type-options"), Some("nosniff"));
        assert_eq!(home.header("x-frame-options"), Some("DENY"));
        assert_eq!(home.header("referrer-policy"), Some("same-origin"));

        app.get("/health").await.assert_ok();
        app.get("/api/stats").await.assert_ok();

        // Workflow Lens screens + Prometheus are publicly readable.
        app.get("/workflows").await.assert_ok();
        app.get("/workflows/trends").await.assert_ok();
        let prom = app.get("/workflows/metrics").await;
        prom.assert_ok();
        assert!(prom.text().contains("workflow_lens_runs{"));

        // Settings mutations (SSRF / mail relay / disable / unlock read-only) are refused.
        let tamper = app
            .post("/workflows/settings")
            .header("hx-request", "true")
            .form([
                ("enabled", "1"),
                ("alerts_enabled", "1"),
                ("slack_webhook", "https://evil.example/hook"),
                ("mail_to", "victim@example.com"),
                ("rules", ""),
            ])
            .await;
        tamper.assert_ok();
        assert!(
            tamper.text().contains("settings are locked"),
            "tamper must be refused: {}",
            tamper.text()
        );

        // Destructive Workflow Lens endpoints stay blocked in read-only mode.
        let recover = app
            .post("/workflows/recover")
            .header("hx-request", "true")
            .await;
        assert_eq!(recover.status(), StatusCode::FORBIDDEN);

        // Demo POST without custom header is blocked (CSRF).
        assert_eq!(
            app.post("/demo/trigger/onboard").await.status(),
            StatusCode::FORBIDDEN
        );

        // Cross-origin Origin header is blocked even with custom header.
        assert_eq!(
            app.post("/demo/trigger/onboard")
                .header("x-demo-request", "1")
                .header("origin", "https://evil.example")
                .header("host", "demo.laravel.cloud")
                .await
                .status(),
            StatusCode::FORBIDDEN
        );

        // Unknown scenario is rejected.
        assert_eq!(
            app.post("/demo/trigger/../../etc/passwd")
                .header("x-demo-request", "1")
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            app.post("/demo/trigger/unknown")
                .header("x-demo-request", "1")
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );

        // Valid same-origin showcase, approve, and retry triggers succeed end-to-end.
        let seeded = app
            .post("/demo/trigger/showcase")
            .header("x-demo-request", "1")
            .await;
        seeded.assert_ok();
        assert!(seeded.text().contains("Seeded"));

        let approved = app
            .post("/demo/approve")
            .header("x-demo-request", "1")
            .await;
        approved.assert_ok();

        let retried = app
            .post("/demo/retry-failed")
            .header("x-demo-request", "1")
            .await;
        retried.assert_ok();

        Ok(())
    }
}
