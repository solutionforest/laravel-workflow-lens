//! Shared setup for the database tests. They run against SQLite in memory unless
//! `LENS_TEST_DATABASE_URL` names a server, whose tables they drop and recreate.

use laravel::Application;
use laravel::config::database::ConnectionConfig;
use laravel::db::{self, AnyConnection};
use laravel::foundation::ApplicationBuilder;
use tokio::sync::{Mutex, MutexGuard};

mod schema {
    laravel::workflow::tables!();
}

mod queue_schema {
    laravel::queue::tables!();
}

/// One database test at a time: a server database is shared between them.
static LOCK: Mutex<()> = Mutex::const_new(());

fn url() -> String {
    std::env::var("LENS_TEST_DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into())
}

pub(crate) async fn builder() -> (ApplicationBuilder, MutexGuard<'static, ()>) {
    let guard = LOCK.lock().await;
    let builder = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("WORKFLOW_STORE", "database")
        .with_env("QUEUE_CONNECTION", "sync")
        .with_config(|config, _| {
            config.database.default = "primary".into();
            config
                .database
                .connections
                .insert("primary".into(), ConnectionConfig::new(url()));
        });
    (builder, guard)
}

/// Fresh workflow tables, and none of the dashboard's optional ones.
pub(crate) async fn reset(connection: &AnyConnection) -> laravel::Result<()> {
    for table in [
        "workflow_lens_alerts",
        "workflow_lens_metrics",
        "workflow_lens_history",
        "workflow_lens_workers",
        "workflow_lens_audit",
        "workflow_attributes",
        "workflow_resumes",
        "workflow_waits",
        "workflow_steps",
        "workflow_runs",
    ] {
        connection.schema().drop_if_exists(table).await?;
    }
    connection.transaction(schema::migrate).await
}

/// Fresh queue tables, which job batches need.
pub(crate) async fn queue_tables() -> laravel::Result<()> {
    let connection = db::default_connection()?;
    for table in ["jobs", "failed_jobs", "job_batches", "job_batch_outcomes"] {
        connection.schema().drop_if_exists(table).await?;
    }
    connection.transaction(queue_schema::migrate).await
}

pub(crate) async fn fresh() -> laravel::Result<()> {
    reset(&db::default_connection()?).await
}
