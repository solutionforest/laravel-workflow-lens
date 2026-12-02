# Changelog

All notable changes to Workflow Lens are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/). Before 1.0, a minor version may include breaking changes.

## [Unreleased]

### Added
- **`WorkflowLens` service provider: a one-line install.** `providers.add(WorkflowLens::new())` registers the routes, the migrations (shipped in the crate), the history listeners, `workflow:recover` with its heartbeat, and the metrics and alerts tick. Options: `.path()`, `.settings_path()`, `.without_recover_schedule()` and `.without_alerts_schedule()`. Table names come from the app's workflow store config. The manual functions still work.
- MIT licence, and crates.io metadata (licence, homepage, docs.rs, a packaged-file allow-list). The README installs from crates.io (`workflow-lens = "0.2"`) and uses absolute links, so it renders on crates.io.
- CI checks that the crates.io package builds on its own (`cargo publish --dry-run`).

### Changed
- `history::migrate` skips its backfill, instead of failing, when the app's workflow tables don't exist yet or the workflow store isn't the database store. The provider's migrations can then run in any order.

## [0.2.1] - 2026-12-02

### Fixed
- The page of an archived (pruned) run returned 500 because the template read a variable the page didn't pass. Templates now render in strict mode, so a missing variable is caught in tests.
- The docs said to schedule `workflow_lens::metrics::snapshot`, which doesn't compile: the scheduler can't call a function that returns `Result<usize>`. The docs now point to `alerts::tick`. Every example in the API docs is compiled by `cargo test --doc`.

### Changed
- Quality gates: clippy pedantic plus `missing_docs`, `unsafe_code = forbid` and no `unwrap` outside tests, all as errors. Also rustdoc with `-D warnings`, a compiled doc example of the documented setup, an MSRV check (Rust 1.99), and `cargo deny` for advisories, licences and sources. Every public item is documented.
- Numeric conversions are checked or saturating instead of `as` casts, and the settings lock recovers from poisoning instead of panicking.
- Repository: `CONTRIBUTING.md`, `SECURITY.md`, a pull request template and Dependabot.

## [0.2.0] - 2026-12-02

### Added
- **Trends page** (`/workflows/trends`): pure-SVG charts in 5-minute buckets for throughput, failure rate and p95 duration. Windows of 1h, 6h, 24h and 7d, with a per-workflow filter.
- **Metric snapshots:** the optional `workflow_lens::metrics::migrate` adds the `workflow_lens_metrics` and `workflow_lens_alerts` tables. Without them, the page aggregates recent runs on the fly.
- **Alerts:** Slack webhook and email alerts for failure-rate spikes, overdue runs and a stale `workflow:recover` heartbeat, each with a cooldown. Schedule `workflow_lens::alerts::tick` every five minutes.
- **Prometheus:** an opt-in endpoint at `/workflows/metrics`, protected by the IP rules.
- **Docs:** a GitHub Pages documentation site with an Open Graph share image.

### Security
- Slack webhooks must use `https://`, and alert recipients must be plain email addresses. This refuses header injection.
- Alert errors never repeat the webhook URL, which contains the webhook's secret.

### Fixed
- A failing alert channel no longer stops the others from sending. A Slack response outside 2xx counts as a failure.

## [0.1.0] - 2026-12-02

First release. It includes the Dashboard, Workflows, retained run history, the run timeline, the Paused board with overdue detection, the Failures and recovery center with an audit log, IP access rules and read-only mode. Tested against SQLite, PostgreSQL 16, MySQL 8 and MariaDB 10.11.

[Unreleased]: https://github.com/solutionforest/workflow-lens/compare/v0.2.1...HEAD
[0.2.1]: https://github.com/solutionforest/workflow-lens/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/solutionforest/workflow-lens/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/solutionforest/workflow-lens/releases/tag/v0.1.0
