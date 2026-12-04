//! A real Laravel Rust app running real workflows, with workflow-lens mounted. See README.md.

use std::process::ExitCode;

use laravel::Application;
use laravel::queue::Queueable;
use laravel::time::ToSpan;
use laravel::workflow::{Run, workflow};
use laravel_workflow_lens::WorkflowLens;

laravel::db::migrations!(fn app_migrations = "database/migrations");

#[derive(Queueable)]
struct FulfilOrder {
    order_id: i64,
    decline: bool,
    /// Made-up data, to show what the dashboard masks.
    customer: Customer,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Customer {
    email: String,
    card_number: String,
}

fn customer() -> Customer {
    Customer {
        email: "ada@example.com".into(),
        card_number: "4242 4242 4242 4242".into(),
    }
}

#[workflow(name = "order.fulfil")]
impl FulfilOrder {
    async fn handle(self, run: &Run) -> laravel::Result<()> {
        run.step("reserve stock", async {
            Ok::<_, laravel::Error>(self.order_id)
        })
        .await?;
        // A retry succeeds once this file exists, like a payment gateway coming back.
        run.step("charge card", async {
            if self.decline && !std::path::Path::new("gateway-is-back").exists() {
                return Err(laravel::Error::msg("card declined: gateway offline"));
            }
            Ok("charged".to_owned())
        })
        .tries(1)
        .await?;
        Ok(())
    }
}

#[derive(Queueable)]
struct ApproveExpense {
    expense_id: i64,
}

#[workflow(name = "expense.approval")]
impl ApproveExpense {
    async fn handle(self, run: &Run) -> laravel::Result<bool> {
        let approved = run
            .wait_for::<bool>(format!("expense.{}.approve", self.expense_id))
            .await?;
        Ok(approved)
    }
}

#[derive(Queueable)]
struct DripEmail;

#[workflow(name = "email.drip")]
impl DripEmail {
    async fn handle(self, run: &Run) -> laravel::Result<()> {
        run.step("send welcome", async { Ok::<_, laravel::Error>(()) })
            .await?;
        run.sleep(3.days()).await?;
        Ok(())
    }
}

/// Several steps, a flaky one that retries with a backoff, and a sleep.
#[derive(Queueable)]
struct OnboardUser {
    mail_down: bool,
    tries: u32,
    nap_seconds: i64,
}

async fn work(millis: u64) -> laravel::Result<()> {
    tokio::time::sleep(std::time::Duration::from_millis(millis)).await;
    Ok(())
}

#[workflow(name = "user.onboard")]
impl OnboardUser {
    async fn handle(self, run: &Run) -> laravel::Result<()> {
        run.step("create account", work(300)).await?;
        run.step("provision workspace", work(900)).await?;
        run.step("send welcome", async {
            work(200).await?;
            if self.mail_down && !std::path::Path::new("mail-is-back").exists() {
                return Err(laravel::Error::msg("SMTP timeout"));
            }
            Ok(())
        })
        .tries(self.tries)
        .backoff([2.minutes()])
        .await?;
        run.sleep(self.nap_seconds.seconds()).await?;
        run.step("send tips", work(250)).await?;
        Ok(())
    }
}

/// Two steps at once, then one that needs both.
#[derive(Queueable)]
struct BuildReport;

#[workflow(name = "report.build")]
impl BuildReport {
    async fn handle(self, run: &Run) -> laravel::Result<()> {
        laravel::task::try_join!(
            run.step("fetch sales", work(400)),
            run.step("fetch refunds", work(600)),
        )?;
        run.step("publish report", work(100)).await?;
        Ok(())
    }
}

/// `GET /start` starts one of each workflow, so there is something to look at.
async fn start() -> laravel::Result<&'static str> {
    FulfilOrder {
        order_id: 1,
        decline: false,
        customer: customer(),
    }
    .start()
    .attribute("channel", "storefront")
    .await?;
    FulfilOrder {
        order_id: 2,
        decline: true,
        customer: customer(),
    }
    .start()
    .attribute("channel", "partner")
    .await?;
    ApproveExpense { expense_id: 7 }.start().await?;
    ApproveExpense { expense_id: 8 }.start().await?;
    DripEmail.start().await?;
    BuildReport.start().await?;
    // Finishes after a one-second nap: the reference path for the others.
    onboard(false, 3, 1).await?;
    // Sleeps for two days.
    onboard(false, 3, 2 * 86_400).await?;
    // Waits two minutes before trying the mail again.
    onboard(true, 3, 1).await?;
    // Out of tries at once.
    onboard(true, 1, 1).await?;
    Ok("started 10 runs")
}

async fn onboard(mail_down: bool, tries: u32, nap_seconds: i64) -> laravel::Result<()> {
    OnboardUser {
        mail_down,
        tries,
        nap_seconds,
    }
    .start()
    .await?;
    Ok(())
}

fn main() -> ExitCode {
    Application::configure()
        // The whole dashboard: routes at /workflows, its migrations, the history listeners,
        // `workflow:recover` with its heartbeat, and the metrics and alerts tick.
        .with_providers(|providers| {
            providers.add(WorkflowLens::new());
        })
        .with_migrations(app_migrations())
        .with_routing(|routing, _| {
            routing.routes(|route| {
                route.get("/start", start);
            });
        })
        .run()
}
