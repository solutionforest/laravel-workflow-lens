# Contributing

## Quality Gates

CI runs every check below on every pull request, and all checks must pass before merge. All warnings are treated as errors (`RUSTFLAGS=-D warnings`).

| Check | Command |
|---|---|
| Formatting | `cargo fmt --check` |
| Lints (Clippy pedantic, `missing_docs`, no `unsafe`, no `unwrap` outside tests) | `cargo clippy --all-targets --features sqlite` (plus `postgres,mysql` and `--no-default-features`) |
| API docs and link validation | `cargo doc --no-deps --features sqlite` |
| Unit, integration, and doc tests | `cargo test --features sqlite` and `cargo test --no-default-features` |
| Minimum Rust version (1.99) | `cargo +1.99 check --all-targets --features sqlite` |
| Dependencies (advisories, licenses, sources) | `cargo deny check` |
| Crates.io package check | `cargo publish --dry-run --features sqlite` |
| Real database engines | `scripts/ci-database.sh postgres:16` (also `mysql:8` and `mariadb:10.11`) |

The lint policy lives under `[lints]` in `Cargo.toml`. If you need to suppress a lint locally, use `#[allow(lint, reason = "...")]` with a clear explanation.

## Conventions

- Pull request titles follow [Conventional Commits](https://www.conventionalcommits.org/).
- Every behavior change includes tests; every bug fix includes a regression test that fails without the fix.
- Templates render in strict mode: referencing an undefined variable is an error, so pass every variable a template reads.
- UI changes include updated screenshots from `examples/app` (`docs/screenshots/*.py`).
- Add user-facing changes to `CHANGELOG.md` under **Unreleased**.

## Releasing

1. Move **Unreleased** entries in `CHANGELOG.md` under the new version heading and bump `version` in `Cargo.toml`.
2. Merge to `main`, push tag `vX.Y.Z`, and create a GitHub release from the changelog.
3. Pushing the `vX.Y.Z` tag automatically runs `.github/workflows/publish.yml` (using the `CARGO_TOKEN` repository secret) to verify tests and publish `laravel-workflow-lens` to crates.io (`cargo publish --features sqlite`). You can also trigger it manually via **Actions → Publish to crates.io → Run workflow**.
