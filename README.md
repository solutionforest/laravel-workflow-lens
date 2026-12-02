# workflow-horizon

A Horizon-style dashboard for [Laravel Rust](https://github.com/laravel/rust) durable workflows (`laravel-rust` 0.1.4).
A library: add it to your app, mount it, and open `/workflows`. Stack: minijinja templates + htmx, embedded in the crate, so no frontend build.

## Install

```toml
workflow-horizon = { git = "https://github.com/solutionforest/workflow-horizon", features = ["sqlite"] } # or mysql / postgres
```

```rust
// in your app builder: use `routes`, not `web`. The dashboard guards its own writes,
// so it needs no session or CSRF middleware.
.with_routing(|routing, _| {
    routing.routes(|route| {
        workflow_horizon::mount(route, workflow_horizon::Config::default());
    });
})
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
- **Retry** makes the same two writes as the framework's `Store::retry` (failed run back to `pending` with `wake_at = now`, failed steps deleted) using the query builder, because `Store::retry` and the queue dispatch are not public. The run is then picked up by `workflow:recover`, so schedule it: `schedule.command("workflow:recover").every_five_minutes();`. Until it runs, the run stays `pending`.
- Bulk actions cover cancel and retry, up to 200 runs per request.

## Screenshots
Taken from [`examples/app`](examples/app), a real Laravel Rust app running real workflows. `docs/screenshots/shoot.py` regenerates them.

### Dashboard
![Dashboard](docs/screenshots/1-dashboard.png)
### Runs
![Runs](docs/screenshots/2-runs.png)
### A failed run
![Failed run](docs/screenshots/3-failed-run.png)
### A run waiting for input
![Waiting run](docs/screenshots/5-waiting-run.png)
### Settings
![Settings](docs/screenshots/7-settings.png)

## Alternatives
[laravel-rust-studio](https://github.com/n7olkachev/laravel-rust-studio) (community, MIT) is a broader inspector (requests, queries, mail, queues) that also lists workflow runs and can resume, retry and cancel them. This crate is only a workflow dashboard, with IP access rules and an on/off panel.

## Design notes
- `Panel` is framework-agnostic (request in, response out) and unit-tested with a fake `Source`. `laravel.rs` is the thin adapter.
- No raw SQL: all reads and writes go through Laravel Rust's query builder (`laravel::db`), not hand-written SQL strings. The Phase 0 spike used raw sqlx; that code is gone.
- Listing reads the workflow tables with the query builder, because `Store::list` takes a `#[non_exhaustive]` `Filter` that code outside the framework can't construct. Run detail uses the public `workflow::find`.
- Cross-site writes are blocked by requiring the `HX-Request` header on the settings POST.

## Not yet
Metrics and charts are Phase 3. Verified against `examples/app` on SQLite only; MySQL and PostgreSQL are untested.
