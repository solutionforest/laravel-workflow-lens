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
- **Settings**: turn the dashboard on or off, read-only flag, and IP allow/deny rules. Saved to `storage/app/workflow-horizon.json`, no restart needed.

## Access rules
Rules are evaluated top to bottom and the first match wins. If any `allow` rule exists, an IP that matches nothing is blocked. The default allows only localhost. The settings page refuses a change that would block the requester's own IP. Turning the dashboard off keeps the settings page reachable so you can turn it back on.

## Design notes
- `Panel` is framework-agnostic (request in, response out) and unit-tested with a fake `Source`. `laravel.rs` is the thin adapter.
- Listing reads the workflow tables with the query builder, because `Store::list` takes a `#[non_exhaustive]` `Filter` that code outside the framework can't construct. Run detail uses the public `workflow::find`.
- Cross-site writes are blocked by requiring the `HX-Request` header on the settings POST.

## Not yet
Run actions (retry, cancel, resume) are Phase 2. Metrics and charts are Phase 3. Not yet verified inside a running Laravel Rust app.
