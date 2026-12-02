# Security Policy

Workflow Lens exposes workflow state and can retry, cancel, and resume runs. Treat it as an internal operator tool.

## Reporting a Vulnerability

Please do not open a public issue. Report security issues privately to the Solution Forest maintainers via GitHub (*Security → Report a vulnerability* when private reporting is enabled), including the affected version, steps to reproduce, and potential impact.

## Security Model

- **Access rules:** Only `localhost` (`127.0.0.1` and `::1`) can access the dashboard by default. Behind a reverse proxy, always configure `middleware.trust_proxies([...])`; otherwise every request appears to originate from the proxy's IP and IP rules cannot distinguish clients.
- **Read-only by default:** Operator actions (retry, cancel, resume, recover, and bulk actions) remain disabled until explicitly unlocked in **Settings**.
- **CSRF protection:** Every state-changing request requires the `HX-Request` header, which cross-site HTML forms cannot set.
- **Webhook secrets:** Slack webhook URLs contain embedded secrets. They are stored in the settings file and are never repeated in error messages or logs.
