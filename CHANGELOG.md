# Changelog

All notable changes to Workflow Lens are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/). Before 1.0, a minor version may include breaking changes.

## [Unreleased]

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

[Unreleased]: https://github.com/solutionforest/workflow-lens/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/solutionforest/workflow-lens/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/solutionforest/workflow-lens/releases/tag/v0.1.0
