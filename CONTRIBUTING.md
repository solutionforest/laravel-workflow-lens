# Contributing

## Quality gates

CI runs all of these on every pull request, and each one must pass before merge. Warnings count as errors (`RUSTFLAGS=-D warnings`).

| Check | Command |
|---|---|
| Formatting | `cargo fmt --check` |
| Lints (clippy pedantic, `missing_docs`, no `unsafe`, no `unwrap` outside tests) | `cargo clippy --all-targets --features sqlite` (and `postgres,mysql`, `--no-default-features`) |
| API docs, including broken links | `cargo doc --no-deps --features sqlite` |
| Unit, integration and doc tests | `cargo test --features sqlite` and `cargo test --no-default-features` |
| Minimum Rust version (1.99) | `cargo +1.99 check --all-targets --features sqlite` |
| Dependencies: advisories, licences, sources | `cargo deny check` |
| The crates.io package builds on its own | `cargo publish --dry-run --features sqlite` |
| Real databases | `scripts/ci-database.sh postgres:16` (also `mysql:8`, `mariadb:10.11`) |

The lint policy lives in `[lints]` in `Cargo.toml`. If you allow a lint locally, use `#[allow(lint, reason = "...")]` with a real reason.

## Conventions

- Pull request titles follow [Conventional Commits](https://www.conventionalcommits.org/).
- Every behaviour change has a test. A bug fix has a test that fails without the fix.
- Templates render in strict mode: an undefined variable is an error. Pass every variable a template reads.
- UI changes include screenshots from `examples/app` (`docs/screenshots/*.py`).
- Add user-facing changes to `CHANGELOG.md` under *Unreleased*.

## Releasing

1. Move *Unreleased* in `CHANGELOG.md` to the new version, and bump `version` in `Cargo.toml`.
2. Merge, tag `vX.Y.Z` on `main`, and create the GitHub release from the changelog.
3. `cargo publish --features sqlite` (the feature only lets the package build on its own; users pick their driver).
