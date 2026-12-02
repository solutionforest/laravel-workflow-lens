# workflow-lens

A Waterline-style dashboard for [Laravel Rust](https://github.com/laravel/rust) durable workflows (`laravel-rust` 0.1.4).
A library: add it to your app, mount it, and open `/workflows`. Stack: minijinja templates + htmx, embedded in the crate, so no frontend build.

## Install

Needs `laravel-rust` 0.1.4 with the **database** workflow store on the default database connection, and a queue worker.

### 1. Dependency
Enable the feature that matches your database. The repository is private, so Cargo needs your GitHub credentials (`CARGO_NET_GIT_FETCH_WITH_CLI=true` uses your `git` setup).

```toml
workflow-lens = { git = "https://github.com/solutionforest/workflow-lens", tag = "v0.2.0", features = ["sqlite"] } # or "mysql" (also for MariaDB) / "postgres"
```

| Database | Feature | `DATABASE_URL` starts with |
|---|---|---|
| SQLite | `sqlite` | `sqlite://` |
| PostgreSQL | `postgres` | `postgres://` |
| MySQL 8 | `mysql` | `mysql://` |
| MariaDB | `mysql` | **`mariadb://`** |

**MariaDB must use `mariadb://`** (or `ConnectionConfig::mariadb`). With `mysql://`, Laravel Rust writes MySQL-only upsert SQL and every workflow step fails with a syntax error.

### 2. Migrations
Alongside your queue tables, add three files to `database/migrations`, named so they run in this order:

```rust
// 2026_01_01_000000_create_workflow_tables.rs   (the framework's own)
laravel::workflow::tables!();
```

```rust
// 2026_01_01_000002_create_workflow_lens_history.rs   (optional: history that survives prune)
pub async fn migrate(connection: &laravel::db::AnyConnection) -> laravel::Result<()> {
    workflow_lens::history::migrate(connection).await
}
```

```rust
// 2026_01_01_000003_create_workflow_lens_audit.rs   (optional: recovery log and heartbeat)
pub async fn migrate(connection: &laravel::db::AnyConnection) -> laravel::Result<()> {
    workflow_lens::audit::migrate(connection).await
}
```

```rust
// 2026_01_01_000004_create_workflow_lens_metrics.rs   (optional: 5-minute trend snapshots and alert cooldowns)
pub async fn migrate(connection: &laravel::db::AnyConnection) -> laravel::Result<()> {
    workflow_lens::metrics::migrate(connection).await
}
```

Run `migrate` before deploying the listeners below.

### 3. Mount, listen, schedule
Put this on the application builder that the web server, queue worker and CLI all share:

```rust
Application::configure()
    // Keeps history. Register before your other workflow listeners.
    .with_events(|events, _| workflow_lens::history::listen(events))
    .with_migrations(laravel::db::migrations!("database/migrations"))
    .with_schedule(|schedule, _| {
        schedule
            .command("workflow:recover")
            .every_five_minutes()
            .on_success(workflow_lens::audit::record_recover); // heartbeat
        schedule
            .call(workflow_lens::alerts::tick)
            .every_five_minutes(); // 5-minute metric snapshots + Slack/email alerts
        schedule.command("workflow:prune").daily();
    })
    .with_routing(|routing, _| {
        // `routes`, not `web`: the dashboard guards its own writes, so it needs no
        // session or CSRF middleware.
        routing.routes(|route| {
            workflow_lens::mount(route, workflow_lens::Config::default());
        });
    })
```

The scheduler needs one cron entry: `* * * * * cd /path/to/app && ./app schedule:run`. Keep `queue:work` running too.

`Config` sets the URL `prefix` (`/workflows`), `settings_path` (`storage/app/workflow-lens.json`, which must be writable and should survive deploys) and the table names `runs_table`, `steps_table`, `waits_table` if you renamed them.

### 4. Access: IP rules and proxies
**Only localhost can open the dashboard at first, and it starts read-only.** There is no login: IP rules are the only access control. Add your addresses under **Settings** (from localhost, for example over an SSH tunnel), or ship the settings file:

```json
{ "enabled": true, "read_only": true,
  "rules": [ { "action": "allow", "cidr": "127.0.0.1" }, { "action": "allow", "cidr": "203.0.113.0/24" } ] }
```

**Behind a load balancer or reverse proxy, configure trusted proxies**, or every request appears to come from the proxy. If the proxy is on the same host, that is `127.0.0.1`, which the default rules allow: **the dashboard would be open to everyone.**

```rust
.with_middleware(|middleware, _| {
    middleware.trust_proxies(["10.0.0.0/8"]); // your proxy's addresses
})
```

Check it before going live: open the Settings page from outside and confirm "Your IP" is your own, or that you get `403`.

## Screens
- **Failures**: see [Failures and recovery](#failures-and-recovery).
- **Dashboard**: counts per status over the latest 1000 runs, plus a red banner and list for [overdue runs](#paused-board-and-overdue-runs). Refreshes every 3 seconds.
- **Workflows**: run totals, success rate, average and p95 elapsed duration, and latest failure by workflow. Select a workflow to open its run history.
- **Runs**: newest first, 50 per page. Filter by status, workflow name, and inclusive UTC start dates. Search by full or partial run ID, attribute name, or attribute value.
- **Paused**: Sleeping, Waiting for token (with inline Resume), and Backoff tabs, plus the overdue list. See [Paused board and overdue runs](#paused-board-and-overdue-runs).
- **Metrics**: 5-minute throughput, failure rate, and p95 duration SVG charts, Slack/email alert notifications with cooldown, and optional Prometheus `/metrics` endpoint. See [Metrics, notifications and Prometheus](#metrics-notifications-and-prometheus).
- **Run detail**: a time-scaled timeline of steps, sleeps and waits. See [Run timeline](#run-timeline).
- **Actions** (Phase 2, off while read-only): **Retry** a failed run, **Cancel** an unfinished run, **Resume** a waiting token with a JSON value, plus bulk retry/cancel from the Runs list. Each asks for confirmation.
- **Settings**: turn the dashboard on or off, read-only flag, and IP allow/deny rules. Saved to `storage/app/workflow-lens.json`, no restart needed.

## Run timeline
Each entry has a bar showing when it ran, with its duration and tries. Unfinished runs refresh every 3 seconds (paused while you type a resume value). The entry a run is stopped on says what it is doing: a sleep countdown, how long a wait has been open and when it times out, or when the next retry is due.

**Expected path**: the latest completed run of the same workflow is the reference. Entries this run has not reached are greyed (`expected`, or `not run` once the run ends). A run that branches differently may not follow it, and there is no reference until one run completes, or after it is pruned.

Limits that come from the framework: a step is recorded only when it returns, fails or schedules a retry, so a step that is executing right now has no bar yet. `workflow::find` does not expose step output. A manual Retry deletes the failed step's record, so its earlier attempts leave the timeline (the [recovery log](#failures-and-recovery) keeps a summary).

## Paused board and overdue runs
**Paused** (`/workflows/paused`) shows what unfinished runs are stopped on, in three tabs: **Sleeping** (soonest wake first), **Waiting for token** (longest first, with the timeout and a Resume form unless read-only) and **Backoff** (failed attempts, next try, last error). It covers the 500 newest paused runs and refreshes every 3 seconds, except while you type a resume value.

A run is **overdue** when, for more than a minute, its wake time has passed, its running worker's lease has been expired, or a resumed wait has not been advanced. Dashboard and Paused then show a red banner (the list stops at 50). The usual cause is a stopped queue worker or no scheduled `workflow:recover`. The dashboard cannot tell which; see the heartbeat below.

If your app renames the waits table, set `Config.waits_table`.

## Failures and recovery
- **Failures** (`/workflows/failures`) groups failed runs by workflow, failed step and error message (newest 10,000), ignoring IDs and numbers so errors like `order 17 declined` and `order 18 declined` group together. **Retry group** retries up to 200 of its runs.
- **Recover overdue** queues an advance job for each overdue run (any queue driver; up to 50 per click). Clicking twice queues duplicate jobs; the run's lease lets only one advance it at a time.
- **Lease lost** marks a running run whose worker lease has expired.
- **Recovery log**: each retry, cancel, resume and recover is kept with the client IP, and a retry keeps what the deleted step had said. Resume values are not stored. Behind a proxy, configure trusted proxies or the IP is the proxy's.
- **Heartbeat**: report successful recover runs and the banner says when the last one was; older than 15 minutes raises a notice.

Add the audit table with a migration (without it the dashboard works and records nothing):

```rust
// database/migrations/..._create_workflow_lens_audit.rs
pub async fn migrate(connection: &laravel::db::AnyConnection) -> laravel::Result<()> {
    workflow_lens::audit::migrate(connection).await
}

// in your schedule
schedule.command("workflow:recover").every_five_minutes()
    .on_success(workflow_lens::audit::record_recover);
```

## Metrics, notifications and Prometheus
- **Trend charts** (`/workflows/trends`): pure SVG charts (no JS library) showing 5-minute throughput (completed / failed / cancelled), failure rate %, and p95 elapsed duration, filterable by timeframe (`1h`, `6h`, `24h`, `7d`) and workflow. Persisted in `workflow_lens_metrics` by scheduling `workflow_lens::alerts::tick` every five minutes (or computed on the fly from recent runs if the table is not migrated yet).
- **Alert notifications**: `workflow_lens::alerts::tick` (or `alerts::check`) checks failure-rate spikes, overdue runs, and stale `workflow:recover` heartbeats every 5 minutes and notifies a Slack incoming webhook and/or email recipients via `laravel::http` and `laravel::mail`, with per-alert cooldowns stored in `workflow_lens_alerts`.
- **Prometheus** (`/workflows/metrics`): opt-in (off by default, toggle in **Settings**). Serves Prometheus 0.0.4 text format (`workflow_lens_runs`, `workflow_lens_overdue_runs`, `workflow_lens_lease_lost_runs`, `workflow_lens_recover_heartbeat_age_seconds`, and per-workflow totals, success ratios, and p95 durations), still guarded by your IP rules.

## Retained run history

The Workflows and Runs pages can read live data immediately. To keep terminal run summaries after Laravel prunes the original rows, add an application migration after `laravel::workflow::tables!()`:

```rust
use laravel::db::AnyConnection;

pub async fn migrate(connection: &AnyConnection) -> laravel::Result<()> {
    workflow_lens::history::migrate(connection).await
}
```

This uses Laravel's database workflow store on the default database connection and backfills terminal runs still present in the store. Run the migration before deploying the history listeners. Register them before other workflow event listeners in the application builder shared by the web app, worker, and CLI:

```rust
.with_events(|events, _| workflow_lens::history::listen(events))
```

`workflow_lens_history` retains one terminal summary per run, including timestamps, step count, available error text, and searchable attributes. An archived run has a read-only summary. The full timeline and payloads are available while Laravel retains the original run. Laravel's `workflow:prune` leaves the summary table intact, so apply your own retention policy to that table as needed.

## Access rules
Rules are evaluated top to bottom and the first match wins. If any `allow` rule exists, an IP that matches nothing is blocked. The default allows only localhost. The settings page refuses a change that would block the requester's own IP. Turning the dashboard off keeps the settings page reachable so you can turn it back on.

## Operator actions
Actions are disabled while **read-only** is on, which is the default; turn it off in Settings. Every action is also checked against the IP rules and needs the `HX-Request` header.

- **Cancel** and **Resume** call the framework's public `workflow::cancel` and `workflow::resume`.
- **Retry** makes the same two writes as the framework's `Store::retry` (failed run back to `pending` with `wake_at = now`, failed steps deleted), then queues the advance job at once on the run's own connection and queue, so `workflow:recover` isn't needed. The framework's advance job type is private, so the dashboard dispatches a stand-in with the same job name (`laravel.workflow.advance.v1`) and data through the public `laravel::queue::dispatch`. The worker runs the framework's own handler, on any queue driver. A test covers this. **Check it when you upgrade `laravel-rust`.** On the `sync` connection the run advances inside the request.
- Bulk actions cover cancel and retry, up to 200 runs per request.

## Screenshots
Taken from [`examples/app`](examples/app), a real Laravel Rust app running real workflows. `docs/screenshots/shoot.py`, `shoot_timeline.py`, `shoot_paused.py` and `shoot_recovery.py` regenerate them.

### Dashboard
![Dashboard](docs/screenshots/1-dashboard.png)
### Workflows
![Workflows](docs/screenshots/2-workflows.png)
### Runs
![Runs](docs/screenshots/2-runs.png)
### A failed run
![Failed run](docs/screenshots/3-failed-run.png)
### Timeline: waiting to retry
![Live retry](docs/screenshots/9-timeline-live-retry.png)
### Timeline: sleeping
![Sleeping](docs/screenshots/10-timeline-sleeping.png)
### Timeline: failed, then retried
![Failed](docs/screenshots/11-timeline-failed.png)
![After retry](docs/screenshots/12-timeline-after-retry.png)
### Paused: sleeping, waiting, backoff
![Sleeping](docs/screenshots/13-paused-sleeping.png)
![Waiting](docs/screenshots/14-paused-waiting.png)
![Backoff](docs/screenshots/15-paused-backoff.png)
### Overdue banner
![Overdue](docs/screenshots/16-overdue-banner.png)
### Failures
![Failures](docs/screenshots/18-failures.png)
### Recovery log
![Recovery log](docs/screenshots/19-recovery-log.png)
### Lease lost
![Lease lost](docs/screenshots/20-lease-lost.png)
### Recover overdue
![Recover overdue](docs/screenshots/21-recover-overdue.png)
### A run waiting for input
![Waiting run](docs/screenshots/5-waiting-run.png)
### Metrics and trends
![Metrics](docs/screenshots/22-metrics-trends.png)
### Settings
![Settings](docs/screenshots/7-settings.png)
### An archived run, after `workflow:prune`
![Archived run](docs/screenshots/8-archived-run.png)

## Design and fonts
The UI follows the laravel.com look: an off-white page in one framed column, thin rules instead of shadows, square corners and small mono labels. It uses [Instrument Sans](https://github.com/Instrument/instrument-sans) and [IBM Plex Mono](https://github.com/IBM/plex) (SIL Open Font License 1.1), embedded in `/assets/lens.css` so nothing loads from a CDN. laravel.com's own typeface is licensed, so it isn't bundled. To change the fonts, replace the files in `assets/fonts/` and run `python3 assets/build-fonts.py`.

## Database tests
The database tests run on SQLite by default. Point them at a server, whose workflow tables they drop and recreate, with:

```shell
LENS_TEST_DATABASE_URL=postgres://user:pass@127.0.0.1:5432/lens_test cargo test --features postgres --lib
```

CI runs them on SQLite, PostgreSQL 16, MySQL 8 and MariaDB 10.11.

## Quality

CI requires formatting, clippy pedantic with `missing_docs` and no `unsafe`, rustdoc without warnings, unit, integration and doc tests, the minimum Rust version (1.99), `cargo deny`, and real PostgreSQL 16, MySQL 8 and MariaDB 10.11 runs. All warnings count as errors. See [CONTRIBUTING.md](CONTRIBUTING.md).

## Alternatives
[laravel-rust-studio](https://github.com/n7olkachev/laravel-rust-studio) (community, MIT) is a broader inspector (requests, queries, mail, queues) that also lists workflow runs and can resume, retry and cancel them. This crate is only a workflow dashboard, with IP access rules and an on/off panel.

## Design notes
- `Panel` is framework-agnostic (request in, response out) and unit-tested with a fake `Source`. `laravel.rs` is the thin adapter.
- No raw SQL: all reads and writes go through Laravel Rust's query builder (`laravel::db`), not hand-written SQL strings. The Phase 0 spike used raw sqlx; that code is gone.
- Listing reads the workflow tables with the query builder, because `Store::list` takes a `#[non_exhaustive]` `Filter` that code outside the framework can't construct. Run detail uses the public `workflow::find`.
- Cross-site writes are blocked by requiring the `HX-Request` header on the settings POST.

## Roadmap
All planned phases through Phase 7b (history, timeline, paused board, failure recovery, DB matrix, metrics, alerts, Prometheus) are implemented.
