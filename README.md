<p align="center">
  <a href="https://solutionforest.github.io/laravel-workflow-lens/">
    <img src="https://raw.githubusercontent.com/solutionforest/laravel-workflow-lens/main/docs/cover.png" alt="Workflow Lens — Durable Workflow Dashboard for Laravel Rust" width="100%">
  </a>
</p>

<p align="center">
  <a href="https://crates.io/crates/laravel-workflow-lens"><img src="https://img.shields.io/crates/v/laravel-workflow-lens.svg" alt="Crates.io"></a>
  <a href="https://docs.rs/laravel-workflow-lens"><img src="https://docs.rs/laravel-workflow-lens/badge.svg" alt="docs.rs"></a>
  <a href="https://github.com/solutionforest/laravel-workflow-lens/actions/workflows/ci.yml"><img src="https://github.com/solutionforest/laravel-workflow-lens/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/solutionforest/laravel-workflow-lens/actions/workflows/laravel-rust-compat.yml"><img src="https://github.com/solutionforest/laravel-workflow-lens/actions/workflows/laravel-rust-compat.yml/badge.svg" alt="Laravel Rust Compatibility"></a>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/rust-1.99%2B-orange.svg" alt="Rust 1.99+"></a>
  <a href="https://github.com/solutionforest/laravel-workflow-lens/blob/main/LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT License"></a>
</p>

<p align="center">
  <a href="https://solutionforest.github.io/laravel-workflow-lens/"><strong>Documentation</strong></a> ·
  <a href="https://solutionforest.github.io/laravel-workflow-lens/#how-it-works">Interactive 3D Flowchart</a> ·
  <a href="https://github.com/solutionforest/laravel-workflow-lens/tree/main/examples/cloud-demo">Laravel Cloud Demo</a> ·
  <a href="https://github.com/solutionforest/laravel-workflow-lens/blob/main/CHANGELOG.md">Changelog</a>
</p>

---

**Workflow Lens** is a Horizon-style observability and recovery dashboard for [Laravel Rust](https://github.com/laravel/rust) durable workflows.

Laravel Rust durable workflows let you write long-running processes — onboarding drips, checkout retries, human approvals, billing pipelines — as plain `async` Rust functions that survive restarts, deploys, and multi-day pauses. **Workflow Lens** plugs in as a single service provider and gives you `/workflows` to inspect Gantt step timelines, sleeping/waiting runs, grouped failures, pure-SVG trends, Slack/email alerts, and Prometheus metrics — with zero frontend build step.

> New to durable workflows? Walk through our interactive **[3D Flowchart Explainer](https://solutionforest.github.io/laravel-workflow-lens/#how-it-works)** on the documentation site.

---

## Compatibility & Status

| Workflow Lens | Laravel Rust | Rust MSRV | Verified Databases | Status |
|---|---|---|---|---|
| `0.2.x` | `0.1.4` | `1.99+` | SQLite, PostgreSQL 16, MySQL 8, MariaDB 10.11 | Pre-1.0 (checked every 3h) |

> **Production readiness:** Workflow Lens is tested across SQLite, PostgreSQL 16, MySQL 8, and MariaDB 10.11, and a scheduled GitHub Action checks compatibility against new `laravel-rust` releases **every 3 hours**. Because `laravel-rust` itself is currently in `0.1.x`, Workflow Lens remains pre-1.0 and will be marked **production-ready** once `laravel-rust` confirms production readiness.

---

## Quick Start

Add `laravel-workflow-lens` to `Cargo.toml` with your database feature (`sqlite`, `postgres`, or `mysql`; MariaDB uses `mysql` with a `mariadb://` URL):

```toml
[dependencies]
laravel-workflow-lens = { version = "0.2", features = ["postgres"] }
```

Register the service provider in `src/main.rs`:

```rust
use laravel::Application;
use laravel_workflow_lens::WorkflowLens;

fn main() -> std::process::ExitCode {
    Application::configure()
        .with_providers(|providers| {
            providers.add(WorkflowLens::new());
        })
        .run()
}
```

Run migrations, start your worker and scheduler, and open **`/workflows`** (restricted to `localhost` and read-only by default):

```shell
./app migrate
./app queue:work
./app schedule:work
```

See the **[Full Documentation](https://solutionforest.github.io/laravel-workflow-lens/)** for custom paths, reverse proxy setup (`trust_proxies`), IP rules, Slack/email alerts, Prometheus scraping, and manual wiring.

---

## Who Can Open It

By default only the IP rules decide (localhost at first). To use your app's own users, add a gate. It returns an operator, a read-only viewer, or `None` for 403:

```rust
use laravel_workflow_lens::{Actor, WorkflowLens};

providers.add(WorkflowLens::new().authorize(|request| {
    Box::pin(async move {
        let user: Option<User> = request.user().await?; // your app's user model
        Ok(user.and_then(|user| match () {
            () if user.is_admin => Some(Actor::operator(user.email)),
            () if user.is_staff => Some(Actor::viewer(user.email)),
            () => None,
        }))
    })
}));
```

- **Viewers** see runs but can't act or open Settings. **Operators** can do both, and the audit log records their name.
- IP rules still apply. Call `.without_ip_rules()` to let the gate decide alone.
- With a gate the routes run in the `web` group, so sessions and CSRF protection work.
- `/workflows/metrics` is for scrapers without a session: it keeps its own switch and the IP rules (with `.without_ip_rules()`, the gate guards it too).
- Upgrading: run `migrate` to add the audit log's name column.

## Queues and Workers

**Queues** (`/workflows/queues`) answers why a run is not moving. For every queue it shows ready, delayed, running and failed jobs, and how many workers are alive. A queue with no worker for 60 seconds, or with a ready job older than 60 seconds, is flagged, and the overdue banner says which. Workers report from inside `queue:work` every 15 seconds; a worker blocked by synchronous code can look stopped. Counts come from Laravel Rust's queue manager, so some drivers show "—".

## Payloads

Turn on **Show payloads** in Settings to see a run's input, logged context, output and step results. It is off by default, and with an authorization gate only operators see it. Values under keys such as `password`, `token`, `secret`, `api_key`, `authorization`, `cookie`, `card*` and `cvv` are always masked; add your own patterns under **Also mask**. Context your app marked hidden is never read.

Masking works on key names and step names. A secret stored under an ordinary name, or quoted inside an error message, is shown. Check your data before turning this on.

## Search and Saved Views

The Runs search box accepts terms, all of which must match:

```text
status:failed workflow:order.* channel:partner after:2026-12-01 before:2026-12-31
```

`workflow:` takes `*` wildcards, `after:` and `before:` are inclusive UTC dates, any other `name:value` matches that run attribute exactly, and a bare word matches part of a run ID or attribute. Quote values with spaces (`team:"north west"`). **Save view** keeps the current filter under a name, shared by everyone who opens the dashboard (stored with the settings, up to 30). With an authorization gate, viewers can use views but not change them.

## Open Trace

Laravel Rust already traces workflows with OpenTelemetry and tags each span with `workflow.run` and `workflow.name`. Enable the framework's `opentelemetry` feature and set `OTEL_EXPORTER_OTLP_ENDPOINT`, then put your tracing tool's search URL under **Trace link** in Settings. Every run gets an **Open trace** button. For Jaeger:

```text
https://jaeger.example.com/search?service=my-app&tags=%7B%22workflow.run%22%3A%22{run_id}%22%7D
```

Placeholders: `{run_id}`, `{workflow}`, and `{from_ms}` / `{to_ms}` (a minute either side of the run, in Unix milliseconds). The link searches by tag because each advance of a run is its own trace.

## Versions

Name the code you deploy and every run records which version finished or failed it:

```rust
providers.add(WorkflowLens::new().version(env!("GIT_SHA"))); // or set APP_VERSION
```

**Failures** then shows how many runs of each group failed on which version, so a bad deploy stands out. The name comes from the process that ran the last step, so queue workers must get it. It is stored with run history (run `migrate` after upgrading); runs finished before that have no version.

## Bulk Actions by Filter

Filter the Runs page, then choose **Retry all…** or **Cancel all…**. You see how many runs match before anything changes, and if more match by the time you confirm, you are asked again. The work runs as a Laravel Rust job batch on your default queue (100 runs per job, 10,000 per action), with a progress bar and **Stop**. Each changed run is recorded in its recovery log.

It needs a queue worker and the `job_batches` table from `laravel::queue::tables!()`. A filter is required, and archived runs are never included. Turning on read-only stops new bulk actions but not one already queued: use **Stop** for that.

## Flow Chart

Each run page draws the run as a flow chart above its timeline: steps, sleeps, and waits in order, entries that ran at the same time side by side, the box the run is stopped on highlighted, and, from the workflow's latest completed run, the rest of the expected path dashed. It is plain server-rendered SVG. Because it is drawn from recorded entries, it shows what happened rather than the code's branches, and a step that is executing right now appears once it returns.

## Alerts

Besides the overall failure rate, overdue and heartbeat alerts, set limits per workflow under **Settings**:

```text
order.* failure_rate=10 p95=30s
email.drip failure_rate=25
```

The first matching line wins, over the last hour, once the workflow has finished at least the minimum number of runs; one check raises at most 20 workflow alerts. Channels: Slack webhook, email, any `https` endpoint (JSON with `source`, `key`, `title`, `body`), and PagerDuty (Events API v2 routing key). PagerDuty incidents are grouped per alert but not resolved automatically. Webhook URLs and keys are kept in the settings file, so protect it.

## Export and Retention

On the Runs page, **CSV** and **JSON** download the runs matching the current filter (newest 50,000; JSON says if it was cut). Exports hold run IDs, workflow, status, times, and error text, never payloads. Viewers can't export. CSV cells that a spreadsheet would run as a formula are prefixed with `'`.

History is kept forever unless you set **History retention** in Settings (7 to 3650 days). A daily task then permanently deletes this dashboard's archived run summaries older than that. It never touches your workflow tables, the recovery log, or metrics. Export first if you need a copy.

## Display and Keyboard

The footer switches the **theme** (auto follows your system) and **time** display (UTC or your browser's timezone; hover a time for UTC). Both are remembered in your browser only. Date filters, charts, alerts, and exports stay in UTC.

`/` jumps to the search box, `j` and `k` move through a table of runs, and `Enter` opens the selected one.

## Preview

![Workflow Lens Dashboard](https://raw.githubusercontent.com/solutionforest/laravel-workflow-lens/main/docs/screenshots/1-dashboard.png)

![Run Timeline & Expected Path](https://raw.githubusercontent.com/solutionforest/laravel-workflow-lens/main/docs/screenshots/11-timeline-failed.png)

> See all screens (Paused Board, Failure Grouping, SVG Metrics, and Settings) in the **[Documentation](https://solutionforest.github.io/laravel-workflow-lens/)**.

---

## Interactive Demos

- **[`examples/cloud-demo`](https://github.com/solutionforest/laravel-workflow-lens/tree/main/examples/cloud-demo)** — Security-hardened **Laravel Cloud** demo with one-click workflow triggers, a live **3D Three.js flowchart**, and immutable `ReadOnlySettings`.
- **[`examples/app`](https://github.com/solutionforest/laravel-workflow-lens/tree/main/examples/app)** — Local writable playground for testing retries, cancellations, resumes, and bulk recovery.

---

## License

Workflow Lens is open-source software licensed under the [MIT license](https://github.com/solutionforest/laravel-workflow-lens/blob/main/LICENSE). Embedded Instrument Sans and IBM Plex Mono fonts are licensed under the SIL Open Font License 1.1.
