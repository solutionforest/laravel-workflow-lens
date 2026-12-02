# Example app

A real Laravel Rust app (SQLite, `database` queue and workflow store) with four workflow runs to look at: one completes, one fails at a step, two wait for approval, one sleeps for three days.

```shell
cp .env.example .env
sed -i "s|^APP_KEY=.*|APP_KEY=base64:$(head -c32 /dev/urandom | base64)|" .env
cargo run -- migrate
cargo run -- serve --port=8123          # terminal 1
curl http://127.0.0.1:8123/start        # terminal 2: start the runs
cargo run -- queue:work                 # keep running
```

Open http://127.0.0.1:8123/workflows. Turn off **Read-only** in Settings to use the actions. To try Retry, create a file named `gateway-is-back` in this directory first, then retry the failed order and run `cargo run -- workflow:recover`.
