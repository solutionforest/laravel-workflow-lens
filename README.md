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

Register one service provider and open **`/workflows`** to inspect Gantt timelines, paused runs, failures, queues, trends, alerts, and Prometheus metrics — with zero frontend build step.

> New to durable workflows? Walk through the interactive **[3D Flowchart Explainer](https://solutionforest.github.io/laravel-workflow-lens/#how-it-works)**.

---

## Compatibility & Status

| Workflow Lens | Laravel Rust | Rust MSRV | Verified Databases | Status |
|---|---|---|---|---|
| `0.6.x` | `0.5.0` | `1.99+` | SQLite, PostgreSQL 16, MySQL 8, MariaDB 10.11 | Pre-1.0 (checked every 3h) |
| `0.5.x` | `0.3.0` | `1.99+` | SQLite, PostgreSQL 16, MySQL 8, MariaDB 10.11 | Pre-1.0 (checked every 3h) |

> Workflow Lens tracks `laravel-rust` `0.5.x` and stays pre-1.0 until the framework itself is production-ready. CI verifies SQLite, PostgreSQL 16, MySQL 8, and MariaDB 10.11.

---

## Quick Start

```toml
[dependencies]
laravel-workflow-lens = { version = "0.6", features = ["postgres"] }
```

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

```shell
./app migrate
./app queue:work
./app schedule:work
```

Open **`/workflows`** (localhost + read-only by default). Full setup — authorization gates, reverse proxies, alerts, payloads, export, and more — lives in the **[documentation](https://solutionforest.github.io/laravel-workflow-lens/)**.

---

## What's Included

- Dashboard, workflows catalog, run Gantt timeline + flow chart, paused board, failure groups
- Queue / worker health, opt-in masked payloads, search + saved views
- Viewer / operator authorization gate, audit log with actor names
- Bulk retry/cancel by filter, CSV/JSON export, optional history retention (off by default)
- Trends (SVG), Slack / email / webhook / PagerDuty alerts, Prometheus scrape endpoint
- Dark / light / auto theme, local or UTC time, keyboard shortcuts

Upgrade notes and breaking changes: **[CHANGELOG](CHANGELOG.md)**. After upgrading, run `migrate`.

---

## Preview

![Workflow Lens Dashboard](https://raw.githubusercontent.com/solutionforest/laravel-workflow-lens/main/docs/screenshots/1-dashboard.png)

![Dark theme run page](https://raw.githubusercontent.com/solutionforest/laravel-workflow-lens/main/docs/screenshots/35-dark-run.png)

---

## Interactive Demos

- **[`examples/cloud-demo`](https://github.com/solutionforest/laravel-workflow-lens/tree/main/examples/cloud-demo)** — Security-hardened Laravel Cloud demo (read-only settings, one-click triggers, 3D flowchart).
- **[`examples/app`](https://github.com/solutionforest/laravel-workflow-lens/tree/main/examples/app)** — Local writable playground for retries, cancellations, resumes, and bulk recovery.

---

## Agents

AI coding agents: start with [`AGENTS.md`](AGENTS.md) and [`SKILLS.md`](SKILLS.md).

---

## License

Workflow Lens is open-source software licensed under the [MIT license](https://github.com/solutionforest/laravel-workflow-lens/blob/main/LICENSE). Embedded Instrument Sans and IBM Plex Mono fonts are licensed under the SIL Open Font License 1.1.
