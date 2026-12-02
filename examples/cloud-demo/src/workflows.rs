//! Real Laravel Rust durable workflows tailored for an easy-to-understand public demo.
//! Zero filesystem or process-local state: retry recovery is tracked in `workflow_lens_audit`
//! so it works identically on a single container or separate Laravel Cloud Web + Worker dynos.

use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use laravel::db::{self, col};
use laravel::queue::Queueable;
use laravel::time::ToSpan;
use laravel::workflow::{self, Run, workflow};
use laravel_workflow_lens::source::Source;

/// Keep the demo database small so public visitors can never exhaust storage.
pub const MAX_TOTAL_RUNS: usize = 150;
/// Refuse new triggers if too many unfinished runs are already queued.
pub const MAX_ACTIVE_RUNS: usize = 80;

static NEXT_ID: AtomicI64 = AtomicI64::new(1);

fn next_id() -> i64 {
    let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let secs = Timestamp::now().as_second().rem_euclid(10_000);
    secs * 100 + (seq % 100)
}

async fn pause(ms: u64) -> laravel::Result<()> {
    tokio::time::sleep(Duration::from_millis(ms)).await;
    Ok(())
}

/// Multi-step customer onboarding: 5 entries with a short sleep so visitors can watch
/// live Gantt timeline progress and expected-path comparison.
#[derive(Queueable)]
pub struct OnboardUser {
    pub user_id: i64,
    pub nap_seconds: i64,
}

#[workflow(name = "user.onboard")]
impl OnboardUser {
    async fn handle(self, run: &Run) -> laravel::Result<()> {
        run.step("create account", pause(250)).await?;
        run.step("provision workspace", pause(650)).await?;
        run.step("send welcome email", pause(200)).await?;
        run.sleep(self.nap_seconds.seconds()).await?;
        run.step("send getting-started tips", pause(200)).await?;
        Ok(())
    }
}

/// Order fulfilment that fails at payment capture until released by "Retry latest failure".
#[derive(Queueable)]
pub struct FulfilOrder {
    pub order_id: i64,
    pub simulate_failure: bool,
}

#[workflow(name = "order.fulfil")]
impl FulfilOrder {
    async fn handle(self, run: &Run) -> laravel::Result<()> {
        run.step("reserve inventory", pause(180)).await?;
        run.step("charge card", async {
            pause(220).await?;
            let recovered: Vec<(String,)> = db::table("workflow_lens_audit")
                .select(["action"])
                .filter(
                    col("action").eq("retry")
                        & col("detail").eq(format!("recovered order {}", self.order_id)),
                )
                .limit(1)
                .get()
                .await?;
            if self.simulate_failure && recovered.is_empty() {
                return Err(laravel::Error::msg(format!(
                    "order {} declined: payment gateway timeout",
                    self.order_id
                )));
            }
            Ok::<_, laravel::Error>(())
        })
        .tries(1)
        .await?;
        run.step("dispatch shipment", pause(150)).await?;
        Ok(())
    }
}

/// Human-in-the-loop approval that suspends on a durable wait token until resumed.
#[derive(Queueable)]
pub struct ApproveExpense {
    pub expense_id: i64,
}

#[workflow(name = "expense.approval")]
impl ApproveExpense {
    async fn handle(self, run: &Run) -> laravel::Result<bool> {
        run.step("validate receipt", pause(150)).await?;
        let approved = run
            .wait_for::<bool>(format!("expense.{}.approve", self.expense_id))
            .await?;
        run.step("post reimbursement", pause(150)).await?;
        Ok(approved)
    }
}

/// Long-running drip campaign that sleeps for 2 days so visitors see countdowns on Paused.
#[derive(Queueable)]
pub struct DripCampaign {
    pub campaign_id: i64,
}

#[workflow(name = "email.drip")]
impl DripCampaign {
    async fn handle(self, run: &Run) -> laravel::Result<()> {
        run.step("send day-1 welcome", pause(120)).await?;
        run.sleep(2.days()).await?;
        run.step("send day-3 follow-up", pause(120)).await?;
        Ok(())
    }
}

/// Enforce storage bounds before starting new demo runs.
pub async fn ensure_capacity() -> laravel::Result<bool> {
    let active: Vec<(String,)> = db::table("workflow_runs")
        .select(["id"])
        .filter(col("status").is_in(["pending", "running", "waiting"]))
        .limit((MAX_ACTIVE_RUNS + 1) as u64)
        .get()
        .await?;
    if active.len() > MAX_ACTIVE_RUNS {
        return Ok(false);
    }
    let total: Vec<(String,)> = db::table("workflow_runs")
        .select(["id"])
        .order_by(col("id").desc())
        .offset(MAX_TOTAL_RUNS as u64)
        .limit(50)
        .get()
        .await?;
    if !total.is_empty() {
        let old_ids: Vec<String> = total.into_iter().map(|(id,)| id).collect();
        for tbl in [
            "workflow_steps",
            "workflow_waits",
            "workflow_resumes",
            "workflow_attributes",
        ] {
            let _ = db::table(tbl)
                .filter(col("run_id").is_in(&old_ids))
                .delete()
                .await;
        }
        let _ = db::table("workflow_runs")
            .filter(
                col("id").is_in(&old_ids)
                    & col("status").is_in(["completed", "failed", "cancelled"]),
            )
            .delete()
            .await;
    }
    Ok(true)
}

/// Start one multi-step onboarding run.
pub async fn trigger_onboard() -> laravel::Result<String> {
    let id = next_id();
    let run = OnboardUser {
        user_id: id,
        nap_seconds: 2,
    }
    .start()
    .attribute("demo", "onboard")
    .await?;
    Ok(run.to_string())
}

/// Start one failing payment run so visitors see Failure grouping & timeline errors.
pub async fn trigger_failure() -> laravel::Result<String> {
    let order_id = next_id();
    let run = FulfilOrder {
        order_id,
        simulate_failure: true,
    }
    .start()
    .attribute("demo", "payment")
    .attribute("order_id", order_id.to_string())
    .await?;
    Ok(run.to_string())
}

/// Start one human-approval run that pauses on a wait token.
pub async fn trigger_approval() -> laravel::Result<String> {
    let expense_id = next_id();
    let run = ApproveExpense { expense_id }
        .start()
        .attribute("demo", "approval")
        .attribute("expense_id", expense_id.to_string())
        .await?;
    Ok(run.to_string())
}

/// Start one 2-day sleeping drip campaign run.
pub async fn trigger_sleep() -> laravel::Result<String> {
    let campaign_id = next_id();
    let run = DripCampaign { campaign_id }
        .start()
        .attribute("demo", "sleep")
        .await?;
    Ok(run.to_string())
}

/// Seed all 4 scenarios plus 12 realistic 5-minute metric snapshot buckets so every screen
/// of Workflow Lens (Dashboard, Workflows, Runs, Timeline, Paused, Failures, Metrics) is rich.
pub async fn seed_showcase() -> laravel::Result<Vec<String>> {
    let mut ids = Vec::new();
    // Reference completed order + failing order
    let ok_order = FulfilOrder {
        order_id: next_id(),
        simulate_failure: false,
    }
    .start()
    .attribute("demo", "showcase")
    .await?;
    ids.push(ok_order.to_string());
    ids.push(trigger_onboard().await?);
    ids.push(trigger_failure().await?);
    ids.push(trigger_approval().await?);
    ids.push(trigger_sleep().await?);
    seed_metrics_snapshots().await?;
    Ok(ids)
}

/// Safely approve the newest waiting `expense.approval` demo token with fixed JSON `true`.
pub async fn approve_latest_wait() -> laravel::Result<Option<String>> {
    let waits: Vec<(String,)> = db::table("workflow_waits")
        .select(["token"])
        .filter(!col("number").is_null() & col("resumed_at").is_null())
        .order_by(col("run_id").desc())
        .limit(1)
        .get()
        .await?;
    let Some((token,)) = waits.into_iter().next() else {
        return Ok(None);
    };
    if !token.starts_with("expense.") || !token.ends_with(".approve") {
        return Ok(None);
    }
    workflow::resume(workflow::Token::<bool>::new(token.clone()), true).await?;
    Ok(Some(token))
}

/// Safely retry and re-queue the newest failed `order.fulfil` demo run so it completes cleanly.
pub async fn retry_latest_failure() -> laravel::Result<Option<String>> {
    let failed: Vec<(String,)> = db::table("workflow_runs")
        .select(["id"])
        .filter(col("workflow").eq("order.fulfil") & col("status").eq("failed"))
        .order_by(col("id").desc())
        .limit(1)
        .get()
        .await?;
    let Some((run_id,)) = failed.into_iter().next() else {
        return Ok(None);
    };
    let attrs: Vec<(String,)> = db::table("workflow_attributes")
        .select(["value"])
        .filter(col("run_id").eq(run_id.as_str()) & col("name").eq("order_id"))
        .limit(1)
        .get()
        .await?;
    let detail = attrs.into_iter().next().map_or_else(
        || "recovered via public demo playground".into(),
        |(val,)| format!("recovered order {val}"),
    );
    let source = laravel_workflow_lens::laravel::DbSource;
    let retried = source.retry(&run_id).await.map_err(laravel::Error::msg)?;
    if retried {
        let _ = source
            .audit(laravel_workflow_lens::source::AuditEntry {
                run_id: run_id.clone(),
                action: "retry".into(),
                actor_ip: "demo-playground".into(),
                actor: None,
                detail: Some(detail),
            })
            .await;
        let _ = source.requeue(&run_id).await;
        Ok(Some(run_id))
    } else {
        Ok(None)
    }
}

/// Populate 12 five-minute snapshot buckets over the last hour so the pure-SVG Metrics page
/// immediately shows meaningful throughput, failure rate, and p95 duration curves.
pub async fn seed_metrics_snapshots() -> laravel::Result<()> {
    let conn = db::default_connection()?;
    if !conn.schema().has_table("workflow_lens_metrics").await? {
        return Ok(());
    }
    let existing: Vec<(i64,)> = db::table("workflow_lens_metrics")
        .select(["total"])
        .limit(1)
        .get()
        .await?;
    if !existing.is_empty() {
        return Ok(());
    }
    let now_bucket = laravel_workflow_lens::metrics::bucket_start(Timestamp::now());
    let series: [(i64, i64, i64, i64, i64, i64); 12] = [
        (11, 14, 13, 1, 0, 1250),
        (10, 18, 17, 1, 0, 1420),
        (9, 22, 20, 2, 0, 1690),
        (8, 19, 18, 1, 0, 1380),
        (7, 25, 24, 1, 0, 1310),
        (6, 30, 24, 5, 1, 2650),
        (5, 28, 21, 7, 0, 3120),
        (4, 24, 21, 3, 0, 1950),
        (3, 21, 20, 1, 0, 1480),
        (2, 26, 25, 1, 0, 1290),
        (1, 29, 28, 1, 0, 1210),
        (0, 23, 22, 1, 0, 1180),
    ];
    for (offset, total, ok, fail, cancel, p95) in series {
        let bucket = now_bucket - SignedDuration::from_mins(offset * 5);
        for (wf, mult_num, mult_den) in
            [("*", 1, 1), ("user.onboard", 3, 5), ("order.fulfil", 2, 5)]
        {
            let t = (total * mult_num / mult_den).max(1);
            let f = fail * mult_num / mult_den;
            let c = cancel * mult_num / mult_den;
            let comp = (t - f - c).max(0);
            let _ = db::table("workflow_lens_metrics")
                .insert_or_ignore(db::values! {
                    bucket: bucket,
                    workflow: wf,
                    total: t,
                    completed: comp,
                    failed: f,
                    cancelled: c,
                    p95_ms: p95,
                })
                .await;
            let _ = ok;
        }
    }
    Ok(())
}
