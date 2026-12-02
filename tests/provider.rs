//! `WorkflowLens` installs the whole dashboard from one `providers.add`. Its own test binary:
//! the dashboard can be mounted once per process.
#![cfg(feature = "sqlite")]

use laravel::Application;
use laravel::config::database::ConnectionConfig;
use laravel::db;
use laravel::testing::{MakesConsoleRequests, MakesHttpRequests};
use laravel_workflow_lens::WorkflowLens;

mod schema {
    laravel::workflow::tables!();
}

#[tokio::test]
async fn one_provider_installs_routes_migrations_and_schedule() -> laravel::Result<()> {
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("WORKFLOW_STORE", "database")
        .with_config(|config, _| {
            config.database.default = "primary".into();
            config
                .database
                .connections
                .insert("primary".into(), ConnectionConfig::new("sqlite::memory:"));
        })
        .with_providers(|providers| {
            providers.add(WorkflowLens::new().settings_path("target/provider-test-settings.json"));
        })
        .create();

    // The app's own workflow tables, then `migrate` runs the provider's migrations with the app's.
    app.scope(async || db::default_connection()?.transaction(schema::migrate).await)
        .await?;
    app.command("migrate").await.assert_successful();
    app.scope(async || {
        let connection = db::default_connection()?;
        for table in [
            "workflow_lens_history",
            "workflow_lens_audit",
            "workflow_lens_workers",
            "workflow_lens_metrics",
            "workflow_lens_alerts",
        ] {
            assert!(
                connection.schema().has_table(table).await?,
                "{table} was not created"
            );
        }
        Ok::<_, laravel::Error>(())
    })
    .await?;

    // Routes: the dashboard answers at its default path.
    app.get("/workflows")
        .await
        .assert_ok()
        .assert_see("Dashboard");

    // Schedule: recover with its heartbeat, and the metrics and alerts tick.
    app.command("schedule:list")
        .await
        .assert_successful()
        .assert_output_contains("workflow:recover");
    Ok(())
}
