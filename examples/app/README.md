# Example app

A real Laravel Rust app (SQLite, `database` queue and workflow store) with nine runs to look at: orders that complete and fail, approvals that wait, a three-day sleep, and a multi-step `user.onboard` workflow that completes, sleeps, backs off before a retry, or fails.

```shell
cp .env.example .env
sed -i "s|^APP_KEY=.*|APP_KEY=base64:$(head -c32 /dev/urandom | base64)|" .env
cargo run -- migrate
cargo run -- serve --port=8123          # terminal 1
curl http://127.0.0.1:8123/start        # terminal 2: start the runs
cargo run -- queue:work                 # keep running
```

Open http://127.0.0.1:8123/workflows. Turn off **Read-only** in Settings to use the actions. To try Retry, create a file named `gateway-is-back` in this directory first, then retry the failed order and run `cargo run -- workflow:recover`.

The completed `user.onboard` run naps for one second, so keep `queue:work` running for it to finish. It then serves as the expected path for the other onboarding runs. Create a file named `mail-is-back` before retrying the failed one.
