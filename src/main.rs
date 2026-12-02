//! Phase 0 spike: standalone axum + minijinja + htmx, reading Laravel Rust's `workflow_runs` directly.
use axum::{extract::State, response::Html, routing::get, Router};
use minijinja::{context, Environment};
use serde::Serialize;
use sqlx::{sqlite::SqlitePoolOptions, Row, SqlitePool};
use std::sync::Arc;

#[derive(Serialize)]
struct Run { id: String, workflow: String, status: String, created_at: String, error: String }

struct App { pool: SqlitePool, env: Environment<'static> }

async fn runs(app: &App) -> Vec<Run> {
    sqlx::query("SELECT id, workflow, status, created_at, error FROM workflow_runs ORDER BY id DESC LIMIT 50")
        .fetch_all(&app.pool).await.unwrap_or_default().iter()
        .map(|r| Run { id: r.get("id"), workflow: r.get("workflow"), status: r.get("status"),
            created_at: r.get("created_at"), error: r.try_get::<Option<String>, _>("error").ok().flatten().unwrap_or_default() })
        .collect()
}

async fn page(State(a): State<Arc<App>>, tpl: &'static str) -> Html<String> {
    let t = a.env.get_template(tpl).unwrap();
    Html(t.render(context! { runs => minijinja::Value::from_serialize(runs(&a).await) }).unwrap())
}

#[tokio::main]
async fn main() {
    let url = std::env::var("DATABASE_URL").unwrap_or("sqlite://workflows.db".into());
    let pool = SqlitePoolOptions::new().connect(&url).await.expect("db");
    let mut env = Environment::new();
    env.set_loader(|n| Ok(std::fs::read_to_string(format!("templates/{n}")).ok()));
    let app = Arc::new(App { pool, env });
    let router = Router::new()
        .route("/", get(|s| page(s, "runs.html")))
        .route("/runs/rows", get(|s| page(s, "rows.html")))
        .route("/static/htmx.min.js", get(|| async { ([("content-type", "text/javascript")], include_str!("../static/htmx.min.js")) }))
        .with_state(app);
    let l = tokio::net::TcpListener::bind("127.0.0.1:8088").await.unwrap();
    axum::serve(l, router).await.unwrap();
}
