# Workflow Lens — Laravel Cloud Public Demo

A self-contained, security-hardened live demo for **Workflow Lens** + **Laravel Rust 0.1.4**, modeled on single-binary Laravel Cloud demos.

Visitors land on `/` to trigger real durable workflows with one click (multi-step onboarding, human approval waits, flaky payment failures, 2-day sleeps, and a full showcase seed), watch live server and run stats update every 2 seconds, and jump straight into `/workflows` to explore every screen of Workflow Lens.

The **Follow a workflow** panel renders each demo workflow as an interactive **3D flowchart** (Three.js): rounded blocks for steps, waits, and sleeps; a diamond for the payment decision; and labeled arrows, including the dashed *retry* loop. Each node mirrors the real step names in `src/workflows.rs`. Step through it with **Back / Next / Play** for plain-language explanations, or trigger a scenario to watch the chart follow that live run: `/api/runs/{id}` reads entries via Laravel Rust's typed `StepInfo` accessors, highlighting the active node with a traveling signal along the incoming arrow. Without WebGL, the full step list and explanations still work, and animations pause automatically under reduced-motion preferences.

## Run Locally (SQLite)

Requires Rust and Node.js 24 or newer. Laravel serves the compiled frontend bundle from `public/demo-assets`.

```shell
cd examples/cloud-demo
cp .env.example .env
npm ci
npm run build
cargo run -- migrate
cargo run -- serve --port=8123
```

Open **http://127.0.0.1:8123** (landing playground) or **http://127.0.0.1:8123/workflows** (Workflow Lens dashboard).

With `DEMO_EMBEDDED_WORKER=true` (the default in `.env.example`), `serve` automatically supervises a local `queue:work --sleep=1 --concurrency=4` child process so one command runs everything.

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
   - `CACHE_STORE=database` (shares Laravel's throttle counters across web instances using the included cache migration)
   - `DEMO_EMBEDDED_WORKER=true` (runs everything in a single web dyno; or set `false` and attach a dedicated Laravel Cloud Worker running `queue:work --sleep=1 --concurrency=4` plus a Scheduler running `schedule:run`)
6. **Health check path:** `/health`

A multi-stage `Dockerfile` (`examples/cloud-demo/Dockerfile`) is also included for container deployments.

## Security Model (Safe for Public Internet Hosting)

| Risk | Mitigation in `examples/cloud-demo` |
|---|---|
| **Settings vandalism / DoS** (disabling dashboard or locking IPs) | Mounted with `laravel_workflow_lens::mount_with_store` + `ReadOnlySettings`: every `POST /workflows/settings` is refused in code; settings are immutable. |
| **SSRF via Slack webhooks** | `alerts.enabled` is locked to `false` and immutable; no outbound HTTP requests can ever be triggered. |
| **Email spam relay** | `alerts.mail_to` is locked empty and immutable; no outbound email can ever be sent. |
| **Destructive operator actions** | `read_only` is locked to `true`; `/workflows/runs/*/retry`, `cancel`, `resume`, `bulk`, `/failures/*/retry`, and `/recover` all return `403`. |
| **Cross-site request forgery (CSRF)** | All `POST /demo/*` routes require `X-Demo-Request: 1` and verify that any supplied `Origin` matches Laravel's proxy-aware request origin. |
| **Flooding / resource exhaustion** | Laravel's cache-backed `Throttle` middleware (15 mutations/min per client, 60/min globally) returns `429` + `Retry-After`; active runs are capped at 80 and finished runs are auto-pruned beyond 150. |
| **Arbitrary user input / filesystem writes** | Fixed allowlisted scenario names (`showcase`, `onboard`, `approval`, `failure`, `sleep`), fixed approval payload (`true`), and zero user-supplied strings or filesystem marker files. |
| **Reverse proxy IP spoofing** | `middleware.trust_proxies` is configured for private cloud proxy CIDRs (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `127.0.0.1/32`). |
| **Clickjacking / MIME sniffing** | Global `SecurityHeaders` middleware sets `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`, `Referrer-Policy: same-origin`, and `Permissions-Policy`. |
