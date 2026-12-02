# syntax=docker/dockerfile:1
# Multi-stage build producing a lean single-binary image for Laravel Cloud or any container host.
# Build for PostgreSQL (Laravel Cloud default):
#   docker build --build-arg DB_FEATURE=postgres -t workflow-lens-demo -f examples/cloud-demo/Dockerfile .
# Build for SQLite (local self-contained test):
#   docker build --build-arg DB_FEATURE=sqlite -t workflow-lens-demo -f examples/cloud-demo/Dockerfile .

FROM node:24-bookworm-slim AS frontend
WORKDIR /app
COPY examples/cloud-demo/package.json examples/cloud-demo/package-lock.json ./
RUN npm ci
COPY examples/cloud-demo/vite.config.js ./
COPY examples/cloud-demo/resources ./resources
RUN npm run build

FROM rust:1.99-bookworm AS builder
ARG DB_FEATURE=postgres
WORKDIR /app

COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY templates ./templates
COPY assets ./assets
COPY examples/cloud-demo/Cargo.toml examples/cloud-demo/Cargo.lock ./examples/cloud-demo/
COPY examples/cloud-demo/src ./examples/cloud-demo/src
COPY examples/cloud-demo/database ./examples/cloud-demo/database

RUN cargo build --release \
    --manifest-path examples/cloud-demo/Cargo.toml \
    --no-default-features \
    --features "${DB_FEATURE}"

FROM debian:bookworm-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --create-home app
WORKDIR /srv/app
COPY --from=builder /app/examples/cloud-demo/target/release/workflow-lens-cloud-demo /srv/app/workflow-lens-cloud-demo
COPY --from=frontend /app/public/demo-assets /srv/app/public/demo-assets
USER app

ENV PORT=8080
ENV APP_ENV=production
ENV APP_DEBUG=false
ENV QUEUE_CONNECTION=database
ENV WORKFLOW_STORE=database
ENV CACHE_STORE=database
ENV DEMO_EMBEDDED_WORKER=true
EXPOSE 8080

# Run migrations idempotently on boot, then start the server.
CMD ["/bin/sh", "-c", "./workflow-lens-cloud-demo migrate && exec ./workflow-lens-cloud-demo serve --host=0.0.0.0 --port=${PORT:-8080}"]
