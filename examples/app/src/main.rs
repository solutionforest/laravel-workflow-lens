//! A real Laravel Rust app running real workflows, with workflow-lens mounted. See README.md.

use std::process::ExitCode;

use laravel::Application;
use laravel::queue::Queueable;
use laravel::time::ToSpan;
use laravel::workflow::{Run, workflow};

#[derive(Queueable)]
struct FulfilOrder {
    order_id: i64,
    decline: bool,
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

/// `GET /start` starts one of each workflow, so there is something to look at.
async fn start() -> laravel::Result<&'static str> {
    FulfilOrder {
        order_id: 1,
        decline: false,
    }
    .start()
    .attribute("channel", "storefront")
    .await?;
    FulfilOrder {
        order_id: 2,
        decline: true,
    }
    .start()
    .attribute("channel", "partner")
    .await?;
    ApproveExpense { expense_id: 7 }.start().await?;
    ApproveExpense { expense_id: 8 }.start().await?;
    DripEmail.start().await?;
    Ok("started 5 runs")
}

fn main() -> ExitCode {
    Application::configure()
        .with_events(|events, _| workflow_lens::history::listen(events))
        .with_migrations(laravel::db::migrations!("database/migrations"))
        .with_routing(|routing, _| {
            // `routes`, not `web`: the dashboard guards its own writes, so no session or CSRF
            // middleware is wanted.
            routing.routes(|route| {
                route.get("/start", start);
                workflow_lens::mount(route, workflow_lens::Config::default());
            });
        })
        .run()
}
