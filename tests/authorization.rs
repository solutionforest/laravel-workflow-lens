//! The authorization gate through the real router. Its own test binary: the dashboard can be
//! mounted once per process.
#![cfg(feature = "sqlite")]

use laravel::Application;
use laravel::config::database::ConnectionConfig;
use laravel::db;
use laravel::testing::{MakesConsoleRequests, MakesHttpRequests};
use laravel_workflow_lens::{Actor, WorkflowLens};

mod schema {
    laravel::workflow::tables!();
}

#[tokio::test]
async fn the_gate_decides_who_sees_and_who_acts() -> laravel::Result<()> {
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
            providers.add(
                WorkflowLens::new()
                    .settings_path("target/authorization-test-settings.json")
                    .authorize(|request| {
                        Box::pin(async move {
                            Ok(match request.header("x-role") {
                                Some("operator") => Some(Actor::operator("o@example.com")),
                                Some("viewer") => Some(Actor::viewer("v@example.com")),
                                _ => None,
                            })
                        })
                    }),
            );
        })
        .create();
    app.scope(async || db::default_connection()?.transaction(schema::migrate).await)
        .await?;
    app.command("migrate").await.assert_successful();

    app.get("/workflows").await.assert_forbidden();
    app.get("/workflows")
        .header("x-role", "viewer")
        .await
        .assert_ok()
        .assert_see("class=\"viewer\"");
    app.get("/workflows/settings")
        .header("x-role", "viewer")
        .await
        .assert_forbidden();
    app.get("/workflows/settings")
        .header("x-role", "operator")
        .await
        .assert_ok();
    // A write without the viewer's right is refused through the router too.
    app.post("/workflows/recover")
        .header("x-role", "viewer")
        .header("hx-request", "true")
        .await
        .assert_forbidden();
    // Assets carry no data and need no session.
    app.get("/workflows/assets/lens.css").await.assert_ok();
    // The scrape endpoint keeps its own switch, which is off by default.
    app.get("/workflows/metrics").await.assert_not_found();
    Ok(())
}
