# Security policy

Workflow Lens shows workflow data and can retry, cancel and resume runs, so it is an operator tool. Treat it as one.

## Reporting a vulnerability

Please do not open a public issue. Report it privately to the Solution Forest maintainers (GitHub: *Security → Report a vulnerability* when private reporting is enabled), with the affected version, the steps to reproduce, and the impact.

## What the dashboard relies on

- **Access rules.** By default only localhost may open the dashboard. Behind a reverse proxy, configure trusted proxies; otherwise every request looks like it comes from the proxy's IP, and the rules can't tell clients apart.
- **Read-only by default.** Run actions stay off until someone turns read-only off in Settings.
- **CSRF.** Every state-changing request needs the `HX-Request` header, which a cross-site form can't set.
- **Secrets.** A Slack webhook URL contains its secret. It is stored in the settings file and never appears in errors or logs.
