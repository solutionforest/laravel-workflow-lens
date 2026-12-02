# workflow-horizon

Horizon-style dashboard for [Laravel Rust](https://github.com/laravel/rust) durable workflows (`laravel-rust` 0.1.4).
Standalone binary: axum + minijinja + htmx, reads the app's `workflow_*` tables directly. Private repo; CI on self-hosted runner.

## Phase 0 findings
- `Store` trait (`list(Filter)`, `find`, `entries`, `overdue`, `retry`, `cancel`) has no aggregates, so a standalone process reads the DB with SQL.
- `workflow_runs` columns: id, workflow, input, context, connection, queue, status, output, error, wake_at, created_at, finished_at, purge_data, plus lease_token / leased_until / unique_key. Steps table keyed by (run_id, kind, name).
- Table names are configurable (`runs_table`, `steps_table`, ...), so they must be settings here.
- minijinja 3.x dropped `Value::from_serialize`; the spike pins 2.24.
- Spike: `DATABASE_URL=sqlite://workflows.db cargo run` serves `/` (runs table, htmx polls `/runs/rows` every 3s) on :8088.
