# Changelog

All notable changes to Workflow Lens are documented in this file. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to
[Semantic Versioning](https://semver.org/). Prior to 1.0, minor releases may include breaking changes.

## [Unreleased]

## [0.6.1] - 2026-12-26

### Changed
- Updated dependencies: `tokio` 1.55.0, `serde` 1.0.230, `serde_json` 1.0.157, and `jiff` 1.1.1 (also in `examples/app`).

## [0.6.0] - 2026-12-26

### Changed
- Support **Laravel Rust 0.5.x**: bumped `laravel-rust` to `0.5.0` (from `0.3.0`, applying the framework's 0.4 and 0.5 upgrade guides). No source changes were required; the compatibility table, examples, and Pages site now reference `laravel-rust` 0.5.0.
- Adjusted template contexts for **MiniJinja 3.1** (`minijinja` bumped from 2.24 to 3.1); templates keep the same output.

## [0.5.0] - 2026-12-09

### Changed
- Support **Laravel Rust 0.3.x**: bumped `laravel-rust` to `0.3.0`. The unified database layer replaced the `Any*` connection types, so bundled and example migrations now take `&laravel::db::Connection` and the worker heartbeat mints its process ID with `laravel::str::uuid7()` (the framework made `RunId::generate` private). The compatibility table, Pages site, and examples now reference `laravel-rust` 0.3.0.
- **Breaking** for manual wiring: the public `history::migrate`, `history::add_version_column`, `audit::migrate`, `metrics::migrate` and `workers::migrate` now take `&laravel::db::Connection` instead of `&AnyConnection`; update your own migration files that call them.

## [0.4.0] - 2026-12-04

### Added
- Vendored the `upgrading-laravel-rust` skill (`.agents/skills/upgrading-laravel-rust/SKILL.md`) and listed it in `AGENTS.md` / `SKILLS.md`, so agents can run future Laravel Rust upgrades from the release's bundled upgrade guide.

### Changed
- Support **Laravel Rust 0.2.x**: bumped `laravel-rust` to `0.2.0` and moved bundled and example migrations to the framework's module-level `laravel::db::migrations!` API. The compatibility table, Pages site, and examples now reference `laravel-rust` 0.2.0.

## [0.3.1] - 2026-12-03

### Changed
- Alert delivery now goes through **Laravel Notifications** instead of direct HTTP/mail calls: email and Slack use the framework's built-in `Mail` and `Slack` channels, and the generic webhook and PagerDuty are package channels. The Settings fields, channel list, error reporting (`<key>: <channel> <status>`) and cooldown behavior are unchanged, so this is not a breaking change. Slack can now also route to a channel with a bot token, not just an incoming webhook.

## [0.3.0] - 2026-12-03

### Fixed
- A custom `settings_path` set through the provider is now honored by scheduled tasks (alerts) in processes that mount no routes.

### Added
- Dark theme (auto, light, dark), UTC or local time display, and keyboard shortcuts (`/` search, `j`/`k` move, `Enter` open). Preferences are stored in the browser.
- Export run history as CSV or JSON from the Runs page (current filter, newest 50,000; operators only; spreadsheet formulas neutralized).
- Optional history retention (off by default, 7–3650 days), pruned daily. `Settings` gains `history_retention_days`; with manual wiring, schedule `history::prune_expired`.
- Alerts: per-workflow failure-rate and p95 limits, a generic `https` webhook, and PagerDuty (Events API v2). `AlertSettings` gains `webhook_url`, `pagerduty_key`, `workflow_rules`; `Snapshot` gains `workflows`.
- Flow chart on the run page: what ran (parallel entries side by side), where the run is stopped, and the expected rest of the path. Server-rendered SVG, no JavaScript.
- **Retry all** / **Cancel all** for every run matching a filter (up to 10,000): shows the count first, runs as a Laravel Rust job batch with progress and Stop, and audits each run. Needs the queue's `job_batches` table and a worker.
- Version tracking: `WorkflowLens::version(..)` (or `APP_VERSION`) records which code finished each run; shown on the run page and per failure group. Run `migrate` for the new history column.
- **Open trace** link on a run, from a URL template in Settings (`{run_id}`, `{workflow}`, `{from_ms}`, `{to_ms}`). `Settings` gains `trace_url`.
- Search terms in the Runs search box (`status:`, `workflow:` with `*`, `after:`, `before:`, `id:`, and `name:value` attributes) and shared saved views. `HistoryQuery` gains `attributes` and `Settings` gains `views`.
- Payload view on the run page: input, logged context, output and step results, masked and operator-only. Off until you turn on **Show payloads** in Settings. Hidden context is never read. `Settings` gains `show_payloads` and `mask` (breaking for struct literals without `..Default::default()`).
- **Queues** page: ready, delayed, running and failed job counts per queue, live workers (reported from a framework tick inside `queue:work`), and a "no worker" or "backlog" diagnosis, also shown in the overdue banner. Run `migrate` for the workers table; with manual wiring, register `workers::beat`.
- Authorization gate (`WorkflowLens::authorize`, or `authorize` with a manual mount) with viewer and operator roles, `without_ip_rules`, and the operator's name in the audit log. Run `migrate` for the new column.
- `AGENTS.md` and `SKILLS.md` for AI coding agents; documentation site covers the new enterprise screens.

### Changed
- **Breaking** for custom `Source` implementations and direct `Panel` callers: `Req` has a new `actor` field, and `AuditEntry` / `AuditRow` have a new `actor` field.
- README trimmed; detailed feature docs live on the GitHub Pages site.

## [0.2.4] - 2026-12-02

### Changed
- Renamed the Cargo crate from `workflow-lens` to **`laravel-workflow-lens`** (`use laravel_workflow_lens::WorkflowLens;`) to match the `solutionforest/laravel-workflow-lens` repository. Database table names (`workflow_lens_*`), Prometheus metric names, and `/workflows` routes remain unchanged.

## [0.2.3] - 2026-12-02

### Added
- Automated crates.io publishing workflow (`.github/workflows/publish.yml`) triggered on `v*` tag pushes or manual dispatch using `secrets.CARGO_TOKEN`.
- Interactive Three.js 3D durable-workflow explainer on the GitHub Pages documentation site (`#how-it-works`) and responsive mobile layout fixes.
- 3-hour scheduled `laravel-rust` compatibility check workflow (`.github/workflows/laravel-rust-compat.yml`).
- README cover banner (`docs/cover.png`), 1280×640 GitHub Social Preview (`docs/social-preview.png`), badges, and `laravel-rust` compatibility matrix.

### Changed
- Renamed the GitHub repository to `solutionforest/laravel-workflow-lens` and updated all repository, Pages, badge, and raw asset URLs.

## [0.2.2] - 2026-12-02

### Added
- **`WorkflowLens` service provider for one-line installation:** `providers.add(WorkflowLens::new())` automatically registers routes, bundled migrations, history listeners, `workflow:recover` with heartbeat reporting, and the 5-minute metrics/alerts tick. Supports `.path()`, `.settings_path()`, `.without_recover_schedule()`, and `.without_alerts_schedule()`, and reads custom table names directly from your workflow store config. Manual setup helpers remain available.
- MIT license and crates.io metadata (license, homepage, docs.rs link, and packaged-file allowlist). Updated `README.md` to install from crates.io (`workflow-lens = "0.2"`) with absolute links and image URLs for crates.io rendering.
- CI packaging check verifying the crates.io archive builds cleanly (`cargo publish --dry-run --features sqlite`).
- Security-hardened **Laravel Cloud public demo** (`examples/cloud-demo/`) with immutable `ReadOnlySettings`, one-click workflow triggers, and an interactive 3D Three.js flowchart explainer.

### Changed
- `history::migrate` now skips backfilling instead of failing when workflow tables do not yet exist or when the non-database workflow store is configured, allowing provider migrations to run in any order.
- CI runs on GitHub-hosted `ubuntu-latest` runners so the public repository never executes untrusted pull requests on a self-hosted runner.
- Polished documentation, GitHub Pages site, rustdoc, and example READMEs for consistent wording and up-to-date setup instructions.

## [0.2.1] - 2026-12-02

### Fixed
- Archived (pruned) run pages returned HTTP 500 because the template referenced a variable the handler did not pass. Templates now render in strict mode so missing variables fail in tests.
- Documentation previously instructed scheduling `workflow_lens::metrics::snapshot`, which fails to compile because the scheduler does not accept `Result<usize>`. Docs now point to `workflow_lens::alerts::tick`, and API doc examples are compiled by `cargo test --doc`.

### Changed
- Added strict quality gates: Clippy pedantic, `missing_docs`, `unsafe_code = "forbid"`, no `unwrap` outside tests, rustdoc with `-D warnings`, compiled doc examples, MSRV 1.99 verification, and `cargo-deny` checks for advisories, licenses, and sources. Documented all public items.
- Replaced `as` numeric casts with checked or saturating conversions, and made the settings lock recover from poisoning instead of panicking.
- Added `CONTRIBUTING.md`, `SECURITY.md`, a pull request template, and Dependabot configuration.

## [0.2.0] - 2026-12-02

### Added
- **Trends page** (`/workflows/trends`): pure-SVG charts in 5-minute buckets for throughput, failure rate, and p95 duration across `1h`, `6h`, `24h`, and `7d` windows with per-workflow filtering.
- **Metric snapshots:** optional `workflow_lens::metrics::migrate` adds the `workflow_lens_metrics` and `workflow_lens_alerts` tables; without them, the page aggregates recent runs on the fly.
- **Alerts:** Slack webhook and email notifications for failure-rate spikes, overdue runs, and stale `workflow:recover` heartbeats with configurable cooldowns via `workflow_lens::alerts::tick`.
- **Prometheus endpoint:** opt-in `/workflows/metrics` endpoint protected by IP access rules.
- **Documentation site:** GitHub Pages documentation with an Open Graph social share image.

### Security
- Slack webhooks now require `https://`, and email recipients are validated as plain addresses to prevent header injection.
- Alert errors never include the webhook URL, preventing embedded webhook secrets from leaking into logs or UI messages.

### Fixed
- A failing alert channel no longer prevents other channels from sending, and non-2xx Slack responses are now treated as delivery failures.

## [0.1.0] - 2026-12-02

Initial release featuring the Dashboard, Workflows catalog, retained run history, time-scaled Gantt run timeline, Paused board with overdue detection, Failures and recovery center with audit logging, IP access rules, and read-only mode. Verified against SQLite, PostgreSQL 16, MySQL 8, and MariaDB 10.11.

[Unreleased]: https://github.com/solutionforest/laravel-workflow-lens/compare/v0.6.1...HEAD
[0.6.1]: https://github.com/solutionforest/laravel-workflow-lens/compare/v0.6.0...v0.6.1
[0.6.0]: https://github.com/solutionforest/laravel-workflow-lens/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/solutionforest/laravel-workflow-lens/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/solutionforest/laravel-workflow-lens/compare/v0.3.1...v0.4.0
[0.3.1]: https://github.com/solutionforest/laravel-workflow-lens/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/solutionforest/laravel-workflow-lens/compare/v0.2.4...v0.3.0
[0.2.4]: https://github.com/solutionforest/laravel-workflow-lens/compare/v0.2.3...v0.2.4
[0.2.3]: https://github.com/solutionforest/laravel-workflow-lens/compare/v0.2.2...v0.2.3
[0.2.2]: https://github.com/solutionforest/laravel-workflow-lens/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/solutionforest/laravel-workflow-lens/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/solutionforest/laravel-workflow-lens/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/solutionforest/laravel-workflow-lens/releases/tag/v0.1.0
