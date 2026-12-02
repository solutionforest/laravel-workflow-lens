# workflow-horizon

A Horizon-style dashboard for [Laravel Rust](https://github.com/laravel/rust) durable workflows (`laravel-rust` 0.1.4).
A library: add it to your app, mount it, and open `/workflows`. Stack: minijinja templates + htmx, embedded in the crate, so no frontend build.

## Install

```toml
workflow-horizon = { git = "https://github.com/solutionforest/workflow-horizon", features = ["sqlite"] } # or mysql / postgres
```

```rust
// in your routes
workflow_horizon::mount(route, workflow_horizon::Config::default());
```

## Screens
- **Dashboard**: counts per status over the latest 1000 runs, plus overdue runs (wake time passed over a minute ago). Refreshes every 3 seconds.
- **Runs**: newest first, filter by status and workflow name.
- **Run detail**: the timeline of steps, sleeps and waits with tries, output and errors.
- **Actions** (Phase 2, off while read-only): **Retry** a failed run, **Cancel** an unfinished run, **Resume** a waiting token with a JSON value, plus bulk retry/cancel from the Runs list. Each asks for confirmation.
- **Settings**: turn the dashboard on or off, read-only flag, and IP allow/deny rules. Saved to `storage/app/workflow-horizon.json`, no restart needed.

## Access rules
Rules are evaluated top to bottom and the first match wins. If any `allow` rule exists, an IP that matches nothing is blocked. The default allows only localhost. The settings page refuses a change that would block the requester's own IP. Turning the dashboard off keeps the settings page reachable so you can turn it back on.

## Operator actions
Actions are disabled while **read-only** is on, which is the default; turn it off in Settings. Every action is also checked against the IP rules and needs the `HX-Request` header.

- **Cancel** and **Resume** call the framework's public `workflow::cancel` and `workflow::resume`.
- **Retry** makes the same two writes as the framework's `Store::retry` (failed run back to `pending` with `wake_at = now`, failed steps deleted) using the query builder, because `Store::retry` and the queue dispatch are not public. The run is then picked up by `workflow:recover`, so schedule that command in your app (the dashboard lists the run under "Overdue" until it is).
- Bulk actions cover cancel and retry, up to 200 runs per request.

## Screenshots
Taken from `examples/demo.rs`, a standalone demo with seeded in-memory data: `cargo run --no-default-features --example demo`, then open http://127.0.0.1:8088/workflows. `docs/screenshots/shoot.py` regenerates them.

| | |
|---|---|
| ![Dashboard](docs/screenshots/1-dashboard.png) | ![Runs with bulk actions](docs/screenshots/2-runs-with-bulk-actions.png) |
| ![After bulk retry](docs/screenshots/3-after-bulk-retry.png) | ![Waiting run with Resume](docs/screenshots/4-waiting-run-resume.png) |
| ![After resume](docs/screenshots/5-after-resume.png) | ![Settings](docs/screenshots/7-settings.png) |

## Design notes
- `Panel` is framework-agnostic (request in, response out) and unit-tested with a fake `Source`. `laravel.rs` is the thin adapter.
- No raw SQL: all reads and writes go through Laravel Rust's query builder (`laravel::db`), not hand-written SQL strings. The Phase 0 spike used raw sqlx; that code is gone.
- Listing reads the workflow tables with the query builder, because `Store::list` takes a `#[non_exhaustive]` `Filter` that code outside the framework can't construct. Run detail uses the public `workflow::find`.
- Cross-site writes are blocked by requiring the `HX-Request` header on the settings POST.

## Not yet
Metrics and charts are Phase 3. Not yet verified inside a running Laravel Rust app: the demo uses fake in-memory data, so the Laravel adapter (`src/laravel.rs`) compiles but has not run.
