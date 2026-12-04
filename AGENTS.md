# Agent Guide — laravel-workflow-lens

Instructions for AI coding agents working in this repository.

## What This Is

Horizon-style observability and recovery dashboard for [Laravel Rust](https://github.com/laravel/rust) durable workflows. Crate name: `laravel-workflow-lens`. Dashboard mounts at `/workflows` (configurable). Zero frontend build: MiniJinja templates + embedded htmx/CSS/fonts.

Docs site: https://solutionforest.github.io/laravel-workflow-lens/  
API docs: https://docs.rs/laravel-workflow-lens  
Changelog: `CHANGELOG.md` · Contributing: `CONTRIBUTING.md` · Skills index: `SKILLS.md`

## Hard Rules

1. **Do not invent framework APIs.** Prefer Laravel Rust primitives (`laravel::db`, queue manager, schedule, notifications/mail/http client as already used). If the engine does not expose a capability (reset-from-step, child workflows, etc.), document the gap — do not reimplement the engine.
2. **No hand-written SQL.** All queries go through `laravel::db` / query builder so SQLite, PostgreSQL, MySQL, and MariaDB stay green.
3. **Quality gates are mandatory** before opening a PR (see `CONTRIBUTING.md`): `fmt`, pedantic clippy, rustdoc `-D warnings`, tests (sqlite + no-default-features), `cargo deny`, package dry-run. Database engines via `scripts/ci-database.sh`.
4. **One user-visible feature per PR.** Conventional Commits titles. Put user-facing notes under **Unreleased** in `CHANGELOG.md`.
5. **Templates are strict.** Every variable a MiniJinja template reads must be passed; missing vars fail tests.
6. **Do not panic in library code.** No `unwrap` outside tests; no `unsafe`; prefer `?` / `expect` with reason / defaults.
7. **Never touch CI workflow config** unless the task explicitly asks for it.
8. **Screenshots:** UI changes update `docs/screenshots/*.png` via the `shoot_*.py` scripts against `examples/app`. Copy notable shots into `site/screenshots/` when documenting on the Pages site.
9. **Secrets stay out of logs/UI.** Mask payload keys; never echo webhook URLs or PagerDuty keys in errors.
10. **Retention deletes permanently.** Keep history retention off by default; never prune framework workflow tables from this crate.

## Layout

| Path | Role |
|---|---|
| `src/provider.rs` | `WorkflowLens` service provider (preferred install path) |
| `src/laravel.rs` | Mount, gate, config, IP rules wiring |
| `src/panel.rs` | Framework-agnostic HTTP panel (`Req` / `Resp`) |
| `src/source.rs` | `Source` trait over run/step data |
| `src/rules.rs` | Settings, roles (`viewer` / `operator`), alerts config |
| `src/history.rs` / `audit.rs` / `metrics.rs` / `workers.rs` | Persistence + migrations helpers |
| `src/queues.rs` / `payload.rs` / `query.rs` / `flow.rs` / `bulk.rs` / `export.rs` / `trace.rs` | Feature modules |
| `templates/` | MiniJinja HTML (strict) |
| `assets/` | `lens.css`, `lens.js`, fonts |
| `database/migrations/` | Bundled migrations (history, audit, metrics, alerts, workers, …) |
| `examples/app` | Writable local playground |
| `examples/cloud-demo` | Read-only Laravel Cloud demo + 3D flow explainer |
| `site/` | GitHub Pages documentation (deployed by `.github/workflows/pages.yml`) |
| `docs/screenshots/` | Source screenshots |

## Install Surface Agents Must Preserve

```rust
providers.add(WorkflowLens::new());
// optional:
//   .path("/ops/workflows")
//   .settings_path(...)
//   .authorize(|req| { ... Actor::operator / viewer / None ... })
//   .without_ip_rules()
//   .version(env!("GIT_SHA"))
//   .without_recover_schedule() / .without_alerts_schedule()
```

Breaking changes to `Req`, `AuditEntry`/`AuditRow`, `Settings`, `AlertSettings`, `Snapshot`, `HistoryQuery`, or public struct literals need a **minor** bump pre-1.0 and a clear CHANGELOG **Breaking** note. Upgrades that add columns must tell operators to run `migrate`.

## Roles & Security Model

- Default: localhost IP allow + read-only on.
- Optional `.authorize(...)`: returns operator (write + Settings), viewer (read-only UI), or 403. With a gate, routes join the `web` group (session + CSRF).
- IP rules still apply unless `.without_ip_rules()`.
- `/workflows/metrics` (Prometheus) is scraper-oriented: own toggle + IP rules (gate also applies when IP rules are ignored).
- Behind a reverse proxy on the same host, apps **must** `trust_proxies` or localhost allow rules become a public hole.

## Testing Shortcuts

```bash
cargo fmt --check
cargo clippy --all-targets --features sqlite
cargo doc --no-deps --features sqlite
cargo test --features sqlite
cargo test --no-default-features
cargo deny check
cargo publish --dry-run --features sqlite
# Real DBs:
scripts/ci-database.sh postgres:16   # also mysql:8, mariadb:10.11
```

Example app: `examples/app` — use for manual Chromium checks and screenshot scripts.

## Release Checklist

1. Move `CHANGELOG.md` **Unreleased** → `## [X.Y.Z] - YYYY-MM-DD`; bump `Cargo.toml` `version`.
2. Sync version pill / JSON-LD / footer in `site/index.html`.
3. Merge to `main`, tag `vX.Y.Z`, create GitHub release from changelog — tag push runs `.github/workflows/publish.yml` (crates.io via `CARGO_TOKEN`).
4. Pages deploy when `site/**` changes on `main`.

## Out of Scope (Do Not Build Here)

- Temporal-style reset / rewrite history / multi-tenant namespaces — engine responsibility.
- Child-workflow trees until Laravel Rust ships them.
- Replacing Slack incoming webhooks with framework Notifications without an explicit breaking-change decision (bot tokens ≠ incoming webhooks).

## Skills

- `upgrading-laravel-rust` (`.agents/skills/upgrading-laravel-rust/SKILL.md`) — upgrade the
  `laravel-rust` dependency, read the new release's bundled `docs/upgrade.md`, apply the breaking
  changes, and verify clippy and tests. Project-local skills are indexed in `SKILLS.md`.

## Communication

- Prefer small reviewable PRs and ask in the issue when product decisions are ambiguous.
- Keep README short; put deep feature docs on the Pages site (`site/index.html`).
