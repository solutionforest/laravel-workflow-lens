# Example App

A local Laravel Rust app (SQLite, `database` queue and workflow store) preconfigured with nine sample runs: orders that complete and fail, approvals that wait for input, a three-day sleep, and multi-step `user.onboard` runs that complete, sleep, back off before a retry, or fail.

```shell
cp .env.example .env
sed -i "s|^APP_KEY=.*|APP_KEY=base64:$(head -c32 /dev/urandom | base64)|" .env
cargo run -- migrate
cargo run -- serve --port=8123          # terminal 1
curl http://127.0.0.1:8123/start        # terminal 2: start the sample runs
cargo run -- queue:work                 # keep running to process jobs
```

Open **http://127.0.0.1:8123/workflows**. To try operator actions, turn off **Read-only** in **Settings**. Before retrying the failed order, create a file named `gateway-is-back` in this directory so the simulated gateway succeeds on retry — Workflow Lens immediately queues the advance job so your running `queue:work` processes it.

The completed `user.onboard` run sleeps for one second, so keep `queue:work` running until it finishes; it then becomes the expected-path reference for the remaining onboarding runs. Create a file named `mail-is-back` before retrying the failed onboarding run.
