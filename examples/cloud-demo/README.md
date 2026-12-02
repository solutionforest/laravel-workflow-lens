# Workflow Lens — Laravel Cloud Public Demo

A self-contained, security-hardened live demo app for **Workflow Lens** + **Laravel Rust 0.1.4**, modeled on single-binary Laravel Cloud demos.

Visitors land on `/` to trigger real durable workflows with one click (multi-step onboarding, human approval waits, flaky payment failures, 2-day sleeps, and full showcase seeding), watch live server & run stats update every 2 seconds, and jump straight into `/workflows` to explore every screen of Workflow Lens.

The **Follow a workflow** panel draws each demo workflow as a **3D flowchart** (Three.js): rounded blocks for steps, waits and sleeps, a diamond for the payment decision, and labelled arrows, including the dashed *retry* loop. The nodes mirror the step names in `src/workflows.rs`. Walk through it with **Back / Next / Play**, with a plain-language explanation of each node. Starting a scenario makes the chart follow that real run: `/api/runs/{id}` returns the run's entries through the framework's typed `StepInfo` accessors, and the node the run is on lights up, with a moving dot on the arrow it arrived by. Without WebGL the same step list and explanations remain, and the animation stops under reduced-motion preferences.

## Run locally (SQLite)

Use Rust and Node.js 24 or newer. Laravel serves the built bundle from `public/demo-assets`.

```shell
cd examples/cloud-demo
cp .env.example .env
npm ci
npm run build
cargo run -- migrate
cargo run -- serve --port=8123
```

Open **http://127.0.0.1:8123** (landing playground) or **http://127.0.0.1:8123/workflows** (Workflow Lens dashboard).

With `DEMO_EMBEDDED_WORKER=true` (the default in `.env.example`), `serve` supervises a local `queue:work --sleep=1` child process automatically — one command runs everything.

## Deploy to Laravel Cloud (PostgreSQL)

1. **Create a new app** in Laravel Cloud pointing to this repository, with a **Managed PostgreSQL** database attached.
2. **Build commands** (with Node.js available in the build environment):
   ```shell
   npm --prefix examples/cloud-demo ci
   npm --prefix examples/cloud-demo run build
   cargo build --release --manifest-path examples/cloud-demo/Cargo.toml --no-default-features --features postgres
   ```
3. **Deploy command (runs migrations idempotently):**
   ```shell
   ./examples/cloud-demo/target/release/workflow-lens-cloud-demo migrate
   ```
4. **Start command:**
   ```shell
   cd examples/cloud-demo
   ./target/release/workflow-lens-cloud-demo serve --host=0.0.0.0 --port=${PORT:-8080}
   ```
5. **Environment variables** (see `.env.laravel-cloud.example`):
   - `APP_ENV=production`
   - `APP_DEBUG=false`
   - `APP_KEY=base64:...` (`openssl rand -base64 32`)
   - `DB_CONNECTION=postgres`
   - `DATABASE_URL=...` (provided by Laravel Cloud Managed PostgreSQL)
   - `QUEUE_CONNECTION=database`
   - `WORKFLOW_STORE=database`
   - `CACHE_STORE=database` (shares Laravel’s throttle counters across web instances using the included cache migration)
   - `DEMO_EMBEDDED_WORKER=true` (single dyno; or set `false` and add a Laravel Cloud Worker running `queue:work --sleep=1` + Scheduler running `schedule:run`)
6. **Health check path:** `/health`

A multi-stage `Dockerfile` is also included (`examples/cloud-demo/Dockerfile`) if you prefer container deploys.

## Security model (safe for public internet hosting)

| Risk | Mitigation in `examples/cloud-demo` |
|---|---|
| **Settings vandalism / DoS** (disabling dashboard or locking IPs) | Mounted with `workflow_lens::mount_with_store` + `ReadOnlySettings`: every `POST /workflows/settings` is refused in code; settings are immutable. |
| **SSRF via Slack webhooks** | `alerts.enabled` is locked `false` and immutable; zero outbound HTTP requests can ever be triggered. |
| **Email spam relay** | `alerts.mail_to` is locked empty and immutable; zero outbound email can ever be sent. |
| **Destructive operator actions** | `read_only` is locked `true`; `/workflows/runs/*/retry`, `cancel`, `resume`, `bulk`, `/failures/*/retry`, and `/recover` all return `403`. |
| **Cross-site request forgery (CSRF)** | All `POST /demo/*` routes require `X-Demo-Request: 1` and verify a supplied `Origin` matches Laravel’s proxy-aware request origin. |
| **Flooding / resource exhaustion** | Laravel’s cache-backed `Throttle` middleware (15 mutations/min per client, 60/min across clients) returning `429` + `Retry-After`; active runs capped at 80 and finished runs auto-pruned beyond 150. |
| **Arbitrary user input / filesystem writes** | Fixed allow-listed scenario names (`showcase`, `onboard`, `approval`, `failure`, `sleep`), fixed approval payload (`true`), zero user-supplied strings or filesystem marker files. |
| **Reverse proxy IP spoofing** | `middleware.trust_proxies` configured for private cloud proxy CIDRs (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `127.0.0.1/32`). |
| **Clickjacking / MIME sniffing** | Global `SecurityHeaders` middleware sets `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`, `Referrer-Policy: same-origin`, `Permissions-Policy`. |
