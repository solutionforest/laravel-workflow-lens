# Workflow Lens

**A live observability and recovery dashboard for [Laravel Rust](https://github.com/laravel/rust) durable workflows.**

Drop it into your Laravel Rust app, mount `/workflows`, and inspect every running, sleeping, waiting, and failed workflow in real time — with zero frontend build step and zero extra infrastructure.

[Documentation](https://solutionforest.github.io/workflow-lens/) · [Interactive Cloud Demo](https://github.com/solutionforest/workflow-lens/tree/main/examples/cloud-demo) · [Changelog](https://github.com/solutionforest/workflow-lens/blob/main/CHANGELOG.md) · [Contributing](https://github.com/solutionforest/workflow-lens/blob/main/CONTRIBUTING.md)

![Workflow Lens Dashboard](https://raw.githubusercontent.com/solutionforest/workflow-lens/main/docs/screenshots/1-dashboard.png)

---

## What Are Laravel Rust Workflows?

Most HTTP requests finish in milliseconds, and most background jobs finish in seconds. Real business processes don't.

Onboarding a customer spans days of timed follow-ups. Fulfilling an order has to retry a flaky payment gateway without double-charging. Approving an expense has to wait until a human clicks **Approve** three days later.

Normally, you'd glue together cron jobs, status columns, retry tables, and ad-hoc recovery scripts. **Laravel Rust durable workflows** let you express those long-running processes as plain `async` Rust functions that survive crashes, server restarts, deploys, and week-long pauses.

### What People Use Them For

- **Customer onboarding & drip campaigns** — create accounts, wait 2 days, send follow-up emails.
- **Checkout & order fulfilment** — reserve inventory, charge cards with automatic retries, and ship orders safely.
- **Human-in-the-loop approvals** — pause a workflow on a durable token until a manager or webhook resumes it.
- **Billing, webhooks & AI pipelines** — orchestrate multi-step external calls reliably across minutes, hours, or weeks.

### Writing a Workflow

A workflow looks like ordinary `async` Rust. Wrap side effects in `run.step(...)`, pause for time with `run.sleep(...)`, or wait for external input with `run.wait_for(...)`:

```rust
use laravel::queue::Queueable;
use laravel::time::ToSpan;
use laravel::workflow::{Run, workflow};

#[derive(Queueable)]
pub struct ApproveExpense {
    pub expense_id: i64,
}

#[workflow(name = "expense.approval")]
impl ApproveExpense {
    async fn handle(self, run: &Run) -> laravel::Result<bool> {
        // 1. Runs once; its result is saved to the database.
        run.step("validate receipt", validate_receipt(self.expense_id)).await?;

        // 2. Releases the worker immediately; resumes days later when approved.
        let approved = run
            .wait_for::<bool>(format!("expense.{}.approve", self.expense_id))
            .await?;

        // 3. Only runs after approval arrives.
        if approved {
            run.step("post reimbursement", post_payout(self.expense_id)).await?;
            run.sleep(2.days()).await?;
            run.step("send receipt email", send_receipt(self.expense_id)).await?;
        }

        Ok(approved)
    }
}
```

Start it from any controller or command — and resume it later from a webhook or admin action:

```rust
// Start a durable run
ApproveExpense { expense_id: 42 }.start().await?;

// Days later, when a manager approves it:
laravel::workflow::resume(
    laravel::workflow::Token::<bool>::new("expense.42.approve"),
    true,
).await?;
```

### How It Works Behind the Scenes

There is no separate orchestration cluster. Everything runs on your existing database and queue worker:

```text
  Start run ──▶ Run step 1 ──▶ Save result in DB ──▶ Sleep / Wait (worker freed)
                                                               │
                                                Timer fires or token resumed
                                                               │
  Completed ◀── Run step 2 ◀── Replay (step 1 loaded from DB, never re-run)
```

1. **State lives in your database.** Laravel Rust stores runs, completed steps, and open wait tokens in `workflow_runs`, `workflow_steps`, and `workflow_waits`.
2. **Finished steps are memoized.** Once `validate receipt` succeeds, its outcome is recorded. If the next step fails or the server restarts, `validate receipt` is never executed a second time.
3. **Pauses cost zero worker capacity.** When a run hits `run.sleep(...)` or `run.wait_for(...)`, the worker exits immediately and picks up other jobs.
4. **Resuming replays safely.** When the timer is due, a token is resumed, or a failed run is retried, a queue worker replays the function: completed steps return instantly from the database and execution picks up right at the next step.

---

## Why Workflow Lens Exists

Laravel Rust gives you a rock-solid durable workflow engine. Once those workflows are running in production, you need answers fast:

- *What is running, sleeping, or waiting for approval right now?*
- *Where did a run fail — and how does its path compare to a healthy run?*
- *Did a queue worker stop, leaving runs overdue?*
- *Which step is throwing the same payment timeout across 40 runs, and how do we retry them all safely?*

**Workflow Lens** is the Horizon-style dashboard built specifically for Laravel Rust workflows. It compiles directly into your application binary (embedded templates, htmx, and self-hosted fonts — no Node build, no external CDN) and supports SQLite, PostgreSQL, MySQL 8, and MariaDB.

| Screen | What it gives you |
|---|---|
| **Dashboard & Workflows** | Live status counts (3s refresh), per-workflow totals, success rates, average & p95 durations. |
| **Runs & Gantt Timeline** | Searchable history (survives `workflow:prune`), time-scaled step bars, and expected-path comparison against the latest completed run. |
| **Paused Board** | Dedicated tabs for **Sleeping**, **Waiting for token** (with inline Resume), and **Backoff**, plus red banners for overdue runs. |
| **Failures & Recovery** | Automatic error grouping (ignoring IDs/numbers), bulk retry/cancel, one-click overdue recovery, and a full recovery audit log. |
| **Metrics, Alerts & Prometheus** | Pure-SVG 5-minute throughput/failure/p95 charts, Slack & email alerts with cooldowns, and an opt-in `/workflows/metrics` endpoint. |
| **Safe by Default** | Starts localhost-only and read-only, with hot-reloaded IP allow/deny rules (or immutable `ReadOnlySettings` for public demos). |

---

## Screenshots

### Gantt Run Timeline & Expected Path
![Run Timeline](https://raw.githubusercontent.com/solutionforest/workflow-lens/main/docs/screenshots/11-timeline-failed.png)

### Paused Board (Sleeping, Waiting for Token, Backoff)
![Paused Board](https://raw.githubusercontent.com/solutionforest/workflow-lens/main/docs/screenshots/14-paused-waiting.png)

### Failure Grouping & Recovery
![Failures](https://raw.githubusercontent.com/solutionforest/workflow-lens/main/docs/screenshots/18-failures.png)

### Pure-SVG 5-Minute Metrics & Trends
![Metrics](https://raw.githubusercontent.com/solutionforest/workflow-lens/main/docs/screenshots/22-metrics-trends.png)

> See all screens and walkthroughs in the **[Full Documentation](https://solutionforest.github.io/workflow-lens/)**.

---

## Quick Install

Requires `laravel-rust` 0.1.4 with the database workflow store (`WORKFLOW_STORE=database`) and a queue worker (`queue:work`).

### 1. Add the crate

Enable the database feature matching your app (`sqlite`, `postgres`, or `mysql` — also used for MariaDB with a `mariadb://` URL):

```toml
[dependencies]
workflow-lens = { version = "0.2", features = ["postgres"] }
```

### 2. Add migrations

Add Laravel's workflow tables plus the optional Workflow Lens tables (retained history, recovery audit log, and 5-minute metric snapshots):

```rust
// database/migrations/2026_01_01_000000_create_workflow_tables.rs
laravel::workflow::tables!();

// database/migrations/2026_01_01_000002_create_workflow_lens_history.rs  (optional)
pub async fn migrate(conn: &laravel::db::AnyConnection) -> laravel::Result<()> {
    workflow_lens::history::migrate(conn).await
}

// database/migrations/2026_01_01_000003_create_workflow_lens_audit.rs    (optional)
pub async fn migrate(conn: &laravel::db::AnyConnection) -> laravel::Result<()> {
    workflow_lens::audit::migrate(conn).await
}

// database/migrations/2026_01_01_000004_create_workflow_lens_metrics.rs  (optional)
pub async fn migrate(conn: &laravel::db::AnyConnection) -> laravel::Result<()> {
    workflow_lens::metrics::migrate(conn).await
}
```

### 3. Mount `/workflows`

Register the dashboard, event listener, and scheduled tasks on your `Application::configure()` builder:

```rust
Application::configure()
    .with_events(|events, _| workflow_lens::history::listen(events))
    .with_migrations(laravel::db::migrations!("database/migrations"))
    .with_schedule(|schedule, _| {
        schedule
            .command("workflow:recover")
            .every_five_minutes()
            .on_success(workflow_lens::audit::record_recover);
        schedule
            .call(workflow_lens::alerts::tick)
            .every_five_minutes();
        schedule.command("workflow:prune").daily();
    })
    .with_routing(|routing, _| {
        routing.routes(|route| {
            workflow_lens::mount(route, workflow_lens::Config::default());
        });
    })
```

Run `migrate`, start your server and `queue:work`, and open **`/workflows`**.

> **Going to production?** Read the **[Documentation Site](https://solutionforest.github.io/workflow-lens/)** for trusted reverse proxy setup, IP allow/deny rules, Slack & email alert configuration, Prometheus scraping, and MariaDB/PostgreSQL notes.

---

## Interactive Demo

Try Workflow Lens locally or deploy a public sandbox to **Laravel Cloud** in minutes:

- **[`examples/cloud-demo`](https://github.com/solutionforest/workflow-lens/tree/main/examples/cloud-demo)** — A security-hardened public demo built for **Laravel Cloud** (PostgreSQL or local SQLite). Trigger real onboarding, approval wait, payment failure, and 2-day sleep workflows with one click, watch them execute live on an interactive **3D Three.js flowchart**, and explore every Workflow Lens screen locked down with immutable `ReadOnlySettings`.
  ```shell
  cd examples/cloud-demo
  cp .env.example .env
  npm ci && npm run build
  cargo run -- migrate
  cargo run -- serve --port=8123
  ```
- **[`examples/app`](https://github.com/solutionforest/workflow-lens/tree/main/examples/app)** — Minimal local playground with writable operator actions enabled so you can test retrying, cancelling, resuming, and bulk recovery from `/workflows`.

---

## Documentation & Links

- **[Full Documentation (GitHub Pages)](https://solutionforest.github.io/workflow-lens/)** — Configuration, IP access rules, reverse proxies, alerts, Prometheus, database matrix, and production checklist.
- **[Changelog](https://github.com/solutionforest/workflow-lens/blob/main/CHANGELOG.md)** — Release history.
- **[Contributing](https://github.com/solutionforest/workflow-lens/blob/main/CONTRIBUTING.md)** — Local test matrix, clippy/rustdoc gates, and PR guidelines.
- **[Security](https://github.com/solutionforest/workflow-lens/blob/main/SECURITY.md)** — Vulnerability reporting and threat model.

## License

Workflow Lens is open-source software licensed under the [MIT license](https://github.com/solutionforest/workflow-lens/blob/main/LICENSE). The embedded Instrument Sans and IBM Plex Mono fonts are under the SIL Open Font License 1.1.
