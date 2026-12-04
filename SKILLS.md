# Skills — laravel-workflow-lens

Project skills for AI agents. Read `AGENTS.md` first, then pick a skill below.

---

## skill: upgrade-laravel-rust

Use `.agents/skills/upgrading-laravel-rust/SKILL.md` (from the `laravel/rust` repo):

1. Record the resolved version with `cargo pkgid laravel-rust`.
2. Bump the `laravel-rust` requirement in `Cargo.toml` (and both `examples/*` manifests), then
   `cargo update -p laravel-rust`.
3. Read the newly installed crate's `docs/upgrade.md` and apply every section newer than the
   starting version, oldest first.
4. Verify: `cargo fmt`, pedantic clippy, rustdoc, tests (sqlite + no-default-features), and the
   example checks. Update the compatibility table and CHANGELOG.

---

## skill: quality-gate

Run the full local gate before any PR:

```bash
cargo fmt --check
cargo clippy --all-targets --features sqlite
cargo doc --no-deps --features sqlite
cargo test --features sqlite && cargo test --no-default-features
cargo deny check
cargo publish --dry-run --features sqlite
```

Optional engines: `scripts/ci-database.sh postgres:16|mysql:8|mariadb:10.11`.

---

## skill: add-dashboard-feature

1. Prefer extending `WorkflowLens` / `Panel` / settings over new top-level crates.
2. Add module under `src/`, wire routes in `laravel` mount, templates under `templates/`, CSS/JS in `assets/` only if needed.
3. Migrations go in `database/migrations/` and degrade gracefully when tables are missing.
4. Honor `viewer` vs `operator`, read-only mode, and CSRF on writes.
5. Tests: unit + feature coverage; regression test for every bugfix.
6. Update **Unreleased** in `CHANGELOG.md`; keep README brief — document deeply in `site/index.html`.
7. Capture screenshots with `docs/screenshots/shoot_*.py` against `examples/app`.
8. One PR, Conventional Commits title.

---

## skill: update-docs-site

1. Edit `site/index.html` (nav, TOC, article sections, version pill, JSON-LD, footer).
2. Copy new screenshots into `site/screenshots/`.
3. Keep `site/app.js` / `site/styles.css` changes minimal and accessible.
4. Push to `main` (or merge PR) so `.github/workflows/pages.yml` deploys.

---

## skill: release-crate

1. Confirm `main` is green and docs/changelog match the code.
2. Bump `version` in `Cargo.toml`; finalize `CHANGELOG.md` section + compare links.
3. Sync `site/index.html` version strings to the same number.
4. Open PR → merge → `git tag vX.Y.Z` → `git push origin vX.Y.Z`.
5. Create GitHub Release from the changelog body; tag push publishes to crates.io.

---

## skill: screenshot-ui

1. Run `examples/app` with migrations, `queue:work`, and seeded scenarios.
2. Use the matching `docs/screenshots/shoot_*.py` (or add one) with Chromium.
3. Commit PNGs under `docs/screenshots/`; promote key frames to `site/screenshots/` when documenting.

---

## skill: authorization-change

1. Gate API: `WorkflowLens::authorize` → `Actor::operator` / `Actor::viewer` / `None`.
2. With a gate, routes must stay on the `web` group (session + CSRF).
3. Audit log records actor name; migrate if columns change.
4. `/metrics` behavior: see `AGENTS.md` security model — do not accidentally require a browser session for scrapers unless `.without_ip_rules()` is intentional.

---

## skill: alerts-and-retention

1. Alerts: Slack webhook, email, generic HTTPS webhook, PagerDuty — secrets only in settings file; never in error text.
2. Do **not** migrate Slack to framework Notifications unless explicitly requested (breaking for incoming webhooks).
3. Retention: default off; only deletes `workflow_lens_*` history summaries; never framework run/step tables.

---

## skill: example-apps

- `examples/app` — writable local playground for retries, bulk actions, payloads, queues.
- `examples/cloud-demo` — read-only public demo; keep `ReadOnlySettings` and security posture intact when changing triggers/UI.
