//! Alert evaluation (failure spike, overdue runs, stale heartbeat) with cooldown, plus
//! Slack webhook and email delivery under the `laravel` feature.

use std::collections::BTreeMap;

use jiff::{SignedDuration, Timestamp};

use crate::query::workflow_matches;
use crate::rules::AlertSettings;
use crate::thresholds::{self, Threshold, WorkflowFigure};

/// Most per-workflow alerts one check raises, so a bad hour is not a flood.
const MAX_WORKFLOW_ALERTS: usize = 20;

/// One notification to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    /// Stable deduplication / cooldown key (`failure_spike`, `overdue`, `heartbeat_stale`).
    pub key: String,
    /// One-line summary, used as the Slack headline and email subject.
    pub title: String,
    /// What happened and what to check.
    pub body: String,
}

/// The figures alert rules are evaluated against.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    /// Runs that finished in the evaluation window.
    pub finished_runs: u64,
    /// Of those, runs that failed.
    pub failed_runs: u64,
    /// Unfinished runs past the overdue grace period.
    pub overdue_runs: usize,
    /// When `workflow:recover` last reported success, if it ever did.
    pub last_recover: Option<Timestamp>,
    /// How each workflow did in the window, for the per-workflow rules.
    pub workflows: Vec<WorkflowFigure>,
}

/// Evaluate alert rules against `snapshot`, suppressing keys still inside their cooldown window.
#[must_use]
pub fn evaluate(
    snapshot: &Snapshot,
    settings: &AlertSettings,
    cooldowns: &BTreeMap<String, Timestamp>,
    now: Timestamp,
) -> Vec<Alert> {
    if !settings.enabled {
        return Vec::new();
    }
    let cooldown = SignedDuration::from_mins(i64::from(settings.cooldown_minutes));
    let cooling = |key: &str| {
        cooldowns
            .get(key)
            .is_some_and(|sent| now - *sent < cooldown)
    };

    let mut alerts = Vec::new();

    if settings.failure_rate_percent > 0
        && snapshot.finished_runs >= u64::from(settings.min_runs.max(1))
        && snapshot.failed_runs * 100
            >= snapshot.finished_runs * u64::from(settings.failure_rate_percent)
        && !cooling("failure_spike")
    {
        let pct = snapshot.failed_runs as f64 * 100.0 / snapshot.finished_runs as f64;
        alerts.push(Alert {
            key: "failure_spike".into(),
            title: format!("Workflow failure rate spike ({pct:.1}%)"),
            body: format!(
                "{} of {} finished workflow runs failed in the last hour (threshold: {}%).",
                snapshot.failed_runs, snapshot.finished_runs, settings.failure_rate_percent
            ),
        });
    }

    if settings.overdue_threshold > 0
        && snapshot.overdue_runs >= settings.overdue_threshold as usize
        && !cooling("overdue")
    {
        let n = snapshot.overdue_runs;
        alerts.push(Alert {
            key: "overdue".into(),
            title: format!("{n} overdue workflow {}", if n == 1 { "run" } else { "runs" }),
            body: format!(
                "{n} workflow {} past the overdue grace period. Check that queue:work and workflow:recover are running.",
                if n == 1 { "run is" } else { "runs are" }
            ),
        });
    }

    if settings.heartbeat_max_age_minutes > 0
        && let Some(last) = snapshot.last_recover
    {
        let max_age = SignedDuration::from_mins(i64::from(settings.heartbeat_max_age_minutes));
        if now - last > max_age && !cooling("heartbeat_stale") {
            let mins = ((now - last).as_secs() / 60).max(1);
            alerts.push(Alert {
                key: "heartbeat_stale".into(),
                title: format!("workflow:recover heartbeat stale ({mins}m ago)"),
                body: format!(
                    "The last successful workflow:recover heartbeat was {mins} minutes ago (limit: {}m).",
                    settings.heartbeat_max_age_minutes
                ),
            });
        }
    }

    // Rules are checked when saved; a hand-edited file with a mistake raises none.
    let rules = thresholds::parse(&settings.workflow_rules).unwrap_or_default();
    alerts.extend(
        snapshot
            .workflows
            .iter()
            .flat_map(|figure| workflow_alerts(figure, &rules, settings.min_runs))
            .filter(|alert| !cooling(&alert.key))
            .take(MAX_WORKFLOW_ALERTS),
    );

    alerts
}

/// The first rule whose pattern matches decides for a workflow.
fn workflow_alerts(figure: &WorkflowFigure, rules: &[Threshold], min_runs: u32) -> Vec<Alert> {
    let mut alerts = Vec::new();
    let Some(rule) = rules
        .iter()
        .find(|rule| workflow_matches(&rule.pattern, &figure.workflow))
    else {
        return alerts;
    };
    if figure.finished < u64::from(min_runs.max(1)) {
        return alerts;
    }
    let name = &figure.workflow;
    // The cooldown key must fit its column.
    let short: String = name.chars().take(150).collect();
    if let Some(limit) = rule.failure_rate
        && figure.failed * 100 >= figure.finished * u64::from(limit)
    {
        alerts.push(Alert {
            key: format!("wf:{short}:failure_rate"),
            title: format!("{name}: failure rate over {limit}%"),
            body: format!(
                "{} of {} finished runs of {name} failed in the last hour.",
                figure.failed, figure.finished
            ),
        });
    }
    if let Some(limit) = rule.p95_ms
        && figure.p95_ms >= limit
    {
        let human = |ms: u64| crate::timeline::human(i64::try_from(ms).unwrap_or(i64::MAX));
        alerts.push(Alert {
            key: format!("wf:{short}:p95"),
            title: format!("{name}: slow, p95 {}", human(figure.p95_ms)),
            body: format!(
                "95% of {name} runs in the last hour finished within {}; the limit is {}.",
                human(figure.p95_ms),
                human(limit)
            ),
        });
    }
    alerts
}

#[cfg(feature = "laravel")]
pub use delivery::{check, check_with, tick};

#[cfg(feature = "laravel")]
mod delivery {
    use std::collections::BTreeMap;

    use jiff::{SignedDuration, Timestamp};
    use laravel::db::{self, col};
    use laravel::http::client;
    use laravel::mail::{Address, Message};
    use laravel::notification::{self, Receives, ReceivesMail, ReceivesSlack};
    use laravel::slack;
    use serde::{Deserialize, Serialize};

    use super::{Alert, Snapshot, WorkflowFigure, evaluate};
    use crate::laravel::{DbSource, active_settings};
    use crate::metrics;
    use crate::rules::AlertSettings;
    use crate::source::Source;

    const ALERTS_TABLE: &str = "workflow_lens_alerts";
    const PAGERDUTY: &str = "https://events.pagerduty.com/v2/enqueue";

    /// One alert, delivered through Laravel Notifications: mail and Slack through the framework's
    /// built-in channels, and the generic webhook and `PagerDuty` as package channels.
    ///
    /// The settings that choose the channels are unchanged from earlier releases, so this keeps
    /// the public settings page and API compatible.
    #[derive(Debug, Clone)]
    struct WorkflowLensAlert {
        key: String,
        title: String,
        body: String,
    }

    impl From<&Alert> for WorkflowLensAlert {
        fn from(alert: &Alert) -> Self {
            Self {
                key: alert.key.clone(),
                title: alert.title.clone(),
                body: alert.body.clone(),
            }
        }
    }

    #[laravel::notification]
    impl WorkflowLensAlert {
        fn mail(&self, _: &AlertRoute) -> Message {
            Message::new()
                .subject(format!("[Workflow Lens] {}", self.title))
                .text(self.body.clone())
        }

        fn slack(&self, _: &AlertRoute) -> slack::Message {
            slack::Message::new(format!("[Workflow Lens] {}\n{}", self.title, self.body))
        }

        #[via(Webhook)]
        fn webhook(&self, _: &AlertRoute) -> WebhookMessage {
            WebhookMessage {
                source: "workflow-lens".into(),
                key: self.key.clone(),
                title: self.title.clone(),
                body: self.body.clone(),
            }
        }

        #[via(PagerDuty)]
        fn pagerduty(&self, _: &AlertRoute) -> PagerDutyMessage {
            PagerDutyMessage {
                dedup_key: format!("workflow-lens:{}", self.key),
                summary: format!("{}. {}", self.title, self.body),
            }
        }
    }

    /// Where one alert goes: a notifiable built from the dashboard settings.
    ///
    /// A channel whose route is `None` is skipped. Each channel is sent to its own route, so a
    /// provider that fails never silences the others.
    #[derive(Debug, Clone)]
    struct AlertRoute {
        mail: Option<Address>,
        slack: Option<slack::Route>,
        webhook: Option<String>,
        pagerduty: Option<String>,
    }

    impl AlertRoute {
        fn mail(address: &str) -> Self {
            Self {
                mail: Some(Address::new(address)),
                slack: None,
                webhook: None,
                pagerduty: None,
            }
        }

        fn slack(url: String) -> Self {
            Self {
                mail: None,
                slack: Some(slack::Route::webhook(url)),
                webhook: None,
                pagerduty: None,
            }
        }

        fn webhook(url: String) -> Self {
            Self {
                mail: None,
                slack: None,
                webhook: Some(url),
                pagerduty: None,
            }
        }

        fn pagerduty(key: String) -> Self {
            Self {
                mail: None,
                slack: None,
                webhook: None,
                pagerduty: Some(key),
            }
        }
    }

    impl ReceivesMail for AlertRoute {
        fn mail_address(&self) -> Option<Address> {
            self.mail.clone()
        }
    }

    impl ReceivesSlack for AlertRoute {
        fn slack_route(&self) -> Option<slack::Route> {
            self.slack.clone()
        }
    }

    impl Receives<Webhook> for AlertRoute {
        fn route(&self) -> Option<String> {
            self.webhook.clone()
        }
    }

    impl Receives<PagerDuty> for AlertRoute {
        fn route(&self) -> Option<String> {
            self.pagerduty.clone()
        }
    }

    /// The generic `https://` webhook channel, posting the alert as JSON.
    #[derive(Debug, Clone, Copy)]
    struct Webhook;

    /// The `PagerDuty` Events API v2 channel.
    #[derive(Debug, Clone, Copy)]
    struct PagerDuty;

    #[derive(Debug, Clone, Serialize, Deserialize)]
    struct WebhookMessage {
        source: String,
        key: String,
        title: String,
        body: String,
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    struct PagerDutyMessage {
        dedup_key: String,
        summary: String,
    }

    #[laravel::notification::channel(name = "workflow-lens.webhook")]
    impl Webhook {
        async fn send(url: String, message: WebhookMessage) -> laravel::Result<()> {
            // A URL can hold a secret, so the error names only the channel and the status.
            let response = client::post(&url)
                .json(&message)
                .send()
                .await
                .map_err(|_| laravel::Error::msg("Webhook could not be reached"))?;
            if response.successful() {
                Ok(())
            } else {
                Err(laravel::Error::msg(format!(
                    "Webhook answered {}",
                    response.status()
                )))
            }
        }
    }

    #[laravel::notification::channel(name = "workflow-lens.pagerduty")]
    impl PagerDuty {
        async fn send(routing_key: String, message: PagerDutyMessage) -> laravel::Result<()> {
            let body = serde_json::json!({
                "routing_key": routing_key,
                "event_action": "trigger",
                // PagerDuty groups repeats of one problem into one incident.
                "dedup_key": message.dedup_key,
                "payload": {
                    "summary": message.summary,
                    "source": "workflow-lens",
                    "severity": "error",
                },
            });
            let response = client::post(PAGERDUTY)
                .json(body)
                .send()
                .await
                .map_err(|_| laravel::Error::msg("PagerDuty could not be reached"))?;
            if response.successful() {
                Ok(())
            } else {
                Err(laravel::Error::msg(format!(
                    "PagerDuty answered {}",
                    response.status()
                )))
            }
        }
    }

    /// Snapshot metrics and evaluate alert rules in one scheduled call:
    ///
    /// ```no_run
    /// laravel::Application::configure().with_schedule(|schedule, _| {
    ///     schedule.call(laravel_workflow_lens::alerts::tick).every_five_minutes();
    /// });
    /// ```
    ///
    /// # Errors
    ///
    /// Fails if the snapshot or the alert check fails; see [`check`].
    pub async fn tick() -> laravel::Result<()> {
        metrics::snapshot().await?;
        check().await?;
        Ok(())
    }

    /// Evaluate and deliver alerts using the currently loaded dashboard settings.
    ///
    /// # Errors
    ///
    /// Fails if the database can't be read, or a channel couldn't deliver an alert. Every
    /// channel is still tried; the error lists the ones that failed.
    pub async fn check() -> laravel::Result<Vec<Alert>> {
        let settings = active_settings();
        check_with(&settings.alerts).await
    }

    /// Evaluate and deliver alerts using explicit [`AlertSettings`].
    ///
    /// # Errors
    ///
    /// As [`check`].
    pub async fn check_with(settings: &AlertSettings) -> laravel::Result<Vec<Alert>> {
        if !settings.enabled {
            return Ok(Vec::new());
        }
        let now = Timestamp::now();
        let snapshot = current_snapshot().await?;
        let cooldowns = load_cooldowns().await?;
        let alerts = evaluate(&snapshot, settings, &cooldowns, now);
        let mut failures = Vec::new();
        for alert in &alerts {
            // Every channel is tried, so a broken Slack webhook doesn't silence email. The
            // cooldown starts once any channel delivered; if none did, the next tick retries.
            let (delivered, errors) = send(alert, settings).await;
            if delivered {
                record_sent(alert, now).await?;
            }
            failures.extend(errors.into_iter().map(|e| format!("{}: {e}", alert.key)));
        }
        if failures.is_empty() {
            Ok(alerts)
        } else {
            Err(laravel::Error::msg(format!(
                "workflow-lens alerts not delivered: {}",
                failures.join("; ")
            )))
        }
    }

    async fn current_snapshot() -> laravel::Result<Snapshot> {
        let runs_table = crate::laravel::runs_table();
        let series = metrics::load(runs_table, None, 1).await?;
        let finished_runs: u64 = series.points.iter().map(|p| p.total).sum();
        let failed_runs: u64 = series.points.iter().map(|p| p.failed).sum();
        let overdue_runs = DbSource.overdue().await.map_err(laravel::Error::msg)?.len();
        let last_recover = DbSource
            .last_recover()
            .await
            .map_err(laravel::Error::msg)?
            .and_then(|t| t.parse::<Timestamp>().ok());
        Ok(Snapshot {
            finished_runs,
            failed_runs,
            overdue_runs,
            last_recover,
            workflows: figures().await?,
        })
    }

    /// Per workflow, over the newest 10,000 runs that finished in the last hour.
    async fn figures() -> laravel::Result<Vec<WorkflowFigure>> {
        let since = Timestamp::now() - SignedDuration::from_hours(1);
        let rows: Vec<(String, String, Timestamp, Timestamp)> =
            db::table(crate::laravel::runs_table())
                .select(["workflow", "status", "created_at", "finished_at"])
                .filter(col("finished_at").ge(since))
                .order_by(col("finished_at").desc())
                .limit(10_000)
                .get()
                .await?;
        let mut found = BTreeMap::<String, (u64, u64, Vec<u64>)>::new();
        for (workflow, status, created, finished) in rows {
            let entry = found.entry(workflow).or_default();
            entry.0 += 1;
            entry.1 += u64::from(status == "failed");
            entry
                .2
                .push(u64::try_from((finished - created).as_millis()).unwrap_or(0));
        }
        Ok(found
            .into_iter()
            .map(|(workflow, (finished, failed, mut durations))| {
                durations.sort_unstable();
                let rank = durations.len() - durations.len() / 20 - 1;
                WorkflowFigure {
                    workflow,
                    finished,
                    failed,
                    p95_ms: durations.get(rank).copied().unwrap_or(0),
                }
            })
            .collect())
    }

    async fn alerts_table_installed() -> laravel::Result<bool> {
        db::default_connection()?
            .schema()
            .has_table(ALERTS_TABLE)
            .await
    }

    async fn load_cooldowns() -> laravel::Result<BTreeMap<String, Timestamp>> {
        if !alerts_table_installed().await? {
            return Ok(BTreeMap::new());
        }
        let rows: Vec<(String, Timestamp)> = db::table(ALERTS_TABLE)
            .select(["alert_key", "last_sent_at"])
            .get()
            .await?;
        Ok(rows.into_iter().collect())
    }

    async fn record_sent(alert: &Alert, now: Timestamp) -> laravel::Result<()> {
        if !alerts_table_installed().await? {
            return Ok(());
        }
        let values = db::values! {
            last_sent_at: now,
            last_detail: alert.body.as_str(),
        };
        let insert = values.clone().set("alert_key", alert.key.as_str());
        if db::table(ALERTS_TABLE).insert_or_ignore(insert).await? == 0 {
            db::table(ALERTS_TABLE)
                .filter(col("alert_key").eq(alert.key.as_str()))
                .update(values)
                .await?;
        }
        Ok(())
    }

    /// Whether any channel delivered, and what went wrong on the others.
    ///
    /// Each channel is sent as its own notification, so a provider that fails never silences the
    /// rest, and the error names only the channel and the status (a URL or key can hold a secret).
    async fn send(alert: &Alert, settings: &AlertSettings) -> (bool, Vec<String>) {
        let notification = WorkflowLensAlert::from(alert);
        let (mut delivered, mut errors) = (false, Vec::new());

        for recipient in settings
            .mail_to
            .split(',')
            .map(str::trim)
            .filter(|r| !r.is_empty())
        {
            let route = AlertRoute::mail(recipient);
            match notification::to(&route).send(notification.clone()).await {
                Ok(()) => delivered = true,
                Err(e) => errors.push(format!("mail to {recipient} failed: {e}")),
            }
        }

        if let Some(url) = non_empty(&settings.slack_webhook) {
            let route = AlertRoute::slack(url.to_owned());
            match notification::to(&route).send(notification.clone()).await {
                Ok(()) => delivered = true,
                Err(e) => errors.push(format!("Slack webhook: {e}")),
            }
        }

        if let Some(url) = non_empty(&settings.webhook_url) {
            let route = AlertRoute::webhook(url.to_owned());
            match notification::to(&route).send(notification.clone()).await {
                Ok(()) => delivered = true,
                Err(e) => errors.push(e.to_string()),
            }
        }

        if let Some(key) = non_empty(&settings.pagerduty_key) {
            let route = AlertRoute::pagerduty(key.to_owned());
            match notification::to(&route).send(notification.clone()).await {
                Ok(()) => delivered = true,
                Err(e) => errors.push(e.to_string()),
            }
        }

        (delivered, errors)
    }

    /// The trimmed value, or `None` when it is empty.
    fn non_empty(value: &str) -> Option<&str> {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then_some(trimmed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(min: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + min * 60).unwrap()
    }

    #[test]
    fn evaluates_all_three_rules_and_respects_cooldown() {
        let settings = AlertSettings {
            enabled: true,
            failure_rate_percent: 25,
            min_runs: 4,
            overdue_threshold: 2,
            heartbeat_max_age_minutes: 15,
            cooldown_minutes: 30,
            ..AlertSettings::default()
        };
        let snap = Snapshot {
            finished_runs: 8,
            failed_runs: 2, // 25%
            overdue_runs: 3,
            last_recover: Some(ts(10)),
            ..Snapshot::default()
        };
        let now = ts(40); // heartbeat is 30m old
        let first = evaluate(&snap, &settings, &BTreeMap::new(), now);
        let keys: Vec<&str> = first.iter().map(|a| a.key.as_str()).collect();
        assert_eq!(keys, ["failure_spike", "overdue", "heartbeat_stale"]);

        // Inside 30m cooldown: suppressed.
        let mut cd = BTreeMap::new();
        cd.insert("failure_spike".into(), ts(25));
        cd.insert("overdue".into(), ts(10)); // exactly 30m ago -> allowed again
        cd.insert("heartbeat_stale".into(), ts(39));
        let second = evaluate(&snap, &settings, &cd, now);
        let keys: Vec<&str> = second.iter().map(|a| a.key.as_str()).collect();
        assert_eq!(keys, ["overdue"]);
    }

    #[test]
    fn disabled_or_below_min_runs_sends_nothing() {
        let mut settings = AlertSettings::default();
        let snap = Snapshot {
            finished_runs: 2,
            failed_runs: 2,
            overdue_runs: 5,
            last_recover: None,
            ..Snapshot::default()
        };
        assert!(evaluate(&snap, &settings, &BTreeMap::new(), ts(100)).is_empty());
        settings.enabled = true;
        settings.overdue_threshold = 0; // disable overdue alert
        assert!(evaluate(&snap, &settings, &BTreeMap::new(), ts(100)).is_empty());
    }

    #[test]
    fn the_first_matching_workflow_rule_decides_after_enough_runs() {
        let settings = AlertSettings {
            enabled: true,
            failure_rate_percent: 0,
            overdue_threshold: 0,
            min_runs: 4,
            workflow_rules: "order.vip failure_rate=1\norder.* failure_rate=50 p95=2s".into(),
            ..AlertSettings::default()
        };
        let figure = |workflow: &str, finished, failed, p95_ms| WorkflowFigure {
            workflow: workflow.into(),
            finished,
            failed,
            p95_ms,
        };
        let snapshot = Snapshot {
            workflows: vec![
                figure("order.vip", 100, 1, 90_000),
                figure("order.fulfil", 4, 2, 2_000),
                figure("order.rare", 3, 3, 90_000),
                figure("order.fine", 10, 4, 1_999),
                figure("email.drip", 10, 10, 90_000),
            ],
            ..Snapshot::default()
        };
        let keys = |cooldowns: &BTreeMap<String, Timestamp>| -> Vec<String> {
            evaluate(&snapshot, &settings, cooldowns, ts(100))
                .into_iter()
                .map(|a| a.key)
                .collect()
        };
        assert_eq!(
            keys(&BTreeMap::new()),
            [
                "wf:order.vip:failure_rate",
                "wf:order.fulfil:failure_rate",
                "wf:order.fulfil:p95"
            ]
        );
        let cooling = BTreeMap::from([("wf:order.fulfil:p95".to_owned(), ts(99))]);
        assert_eq!(keys(&cooling).len(), 2);
    }

    #[cfg(any(feature = "sqlite", feature = "mysql", feature = "postgres"))]
    #[tokio::test]
    async fn webhook_and_pagerduty_carry_the_alert_and_never_leak_secrets() -> laravel::Result<()> {
        use laravel::db;
        use laravel::http::client;
        use laravel::testing::RunsWorkflows;

        let (builder, _guard) = crate::test_db::builder().await;
        let app = builder.create();
        app.scope(async || {
            crate::test_db::fresh().await?;
            crate::metrics::migrate(&db::default_connection()?).await
        })
        .await?;
        let _ = app.workflow(Boom).await;

        app.scope(async || {
            let http = client::fake().with("hooks.example/*", client::response().status(403));
            let settings = AlertSettings {
                enabled: true,
                failure_rate_percent: 0,
                min_runs: 1,
                webhook_url: "https://hooks.example/SECRET".into(),
                pagerduty_key: "0123456789abcdef0123456789abcdef".into(),
                workflow_rules: "alerts.* failure_rate=50".into(),
                ..AlertSettings::default()
            };
            let error = check_with(&settings).await.unwrap_err().to_string();
            assert!(error.contains("Webhook answered 403"), "{error}");
            assert!(
                !error.contains("SECRET") && !error.contains("0123456789"),
                "{error}"
            );
            let sent = http.recorded();
            assert_eq!(sent.len(), 2);
            let all = format!("{sent:?}");
            assert!(all.contains("events.pagerduty.com"), "{all}");
            // PagerDuty got it, so the cooldown holds.
            assert!(check_with(&settings).await?.is_empty());
            Ok(())
        })
        .await
    }

    #[cfg(any(feature = "sqlite", feature = "mysql", feature = "postgres"))]
    #[derive(laravel::queue::Queueable)]
    struct Boom;

    #[cfg(any(feature = "sqlite", feature = "mysql", feature = "postgres"))]
    #[laravel::workflow::workflow(name = "alerts.boom")]
    impl Boom {
        async fn handle(self, run: &laravel::workflow::Run) -> laravel::Result<()> {
            run.step("boom", async { Err::<(), _>(laravel::Error::msg("down")) })
                .tries(1)
                .await
        }
    }

    #[cfg(any(feature = "sqlite", feature = "mysql", feature = "postgres"))]
    #[tokio::test]
    async fn delivers_slack_and_mail_with_persisted_cooldown() -> laravel::Result<()> {
        use laravel::db;
        use laravel::queue::Queueable;
        use laravel::testing::RunsWorkflows;
        use laravel::workflow::{Run, workflow};

        #[derive(Queueable)]
        struct AlwaysFails;

        #[workflow(name = "alerts.fail")]
        impl AlwaysFails {
            async fn handle(self, run: &Run) -> laravel::Result<()> {
                run.step("boom", async { Err::<(), _>(laravel::Error::msg("down")) })
                    .tries(1)
                    .await
            }
        }

        let (builder, _guard) = crate::test_db::builder().await;
        let app = builder.create();
        app.scope(async || {
            crate::test_db::fresh().await?;
            crate::metrics::migrate(&db::default_connection()?).await
        })
        .await?;
        let _ = app.workflow(AlwaysFails).await;

        app.scope(async || {
            let http = laravel::http::client::fake();
            let mail = laravel::mail::fake();
            let settings = AlertSettings {
                enabled: true,
                slack_webhook: "https://hooks.slack.test/services/T00/B00/XXX".into(),
                mail_to: "ops@example.com, oncall@example.com".into(),
                failure_rate_percent: 50,
                min_runs: 1,
                overdue_threshold: 10,
                heartbeat_max_age_minutes: 15,
                cooldown_minutes: 30,
                ..AlertSettings::default()
            };
            let sent = check_with(&settings).await?;
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0].key, "failure_spike");
            assert_eq!(http.recorded().len(), 1);
            assert_eq!(mail.sent::<laravel::mail::Message>().len(), 2);

            // Second run inside cooldown sends nothing.
            let again = check_with(&settings).await?;
            assert!(again.is_empty());
            assert_eq!(http.recorded().len(), 1);
            assert_eq!(mail.sent::<laravel::mail::Message>().len(), 2);
            Ok(())
        })
        .await
    }

    /// A failing Slack webhook neither blocks email nor counts as delivered, and its URL (which
    /// holds the secret) stays out of the error.
    #[cfg(any(feature = "sqlite", feature = "mysql", feature = "postgres"))]
    #[tokio::test]
    async fn a_failing_channel_does_not_silence_the_others() -> laravel::Result<()> {
        use laravel::db;
        use laravel::http::client;
        use laravel::queue::Queueable;
        use laravel::testing::RunsWorkflows;
        use laravel::workflow::{Run, workflow};

        #[derive(Queueable)]
        struct Breaks;

        #[workflow(name = "alerts.breaks")]
        impl Breaks {
            async fn handle(self, run: &Run) -> laravel::Result<()> {
                run.step("boom", async { Err::<(), _>(laravel::Error::msg("down")) })
                    .tries(1)
                    .await
            }
        }

        let (builder, _guard) = crate::test_db::builder().await;
        let app = builder.create();
        app.scope(async || {
            crate::test_db::fresh().await?;
            crate::metrics::migrate(&db::default_connection()?).await
        })
        .await?;
        let _ = app.workflow(Breaks).await;

        app.scope(async || {
            let webhook = "https://hooks.slack.test/services/SECRET";
            let http = client::fake().with("hooks.slack.test/*", client::response().status(500));
            let mail = laravel::mail::fake();
            let mut settings = AlertSettings {
                enabled: true,
                slack_webhook: webhook.into(),
                mail_to: "ops@example.com".into(),
                failure_rate_percent: 50,
                min_runs: 1,
                ..AlertSettings::default()
            };
            let error = check_with(&settings).await.unwrap_err().to_string();
            assert!(error.contains("500"), "{error}");
            assert!(!error.contains("SECRET"), "{error}");
            assert_eq!(http.recorded().len(), 1);
            assert_eq!(mail.sent::<laravel::mail::Message>().len(), 1);

            // Email got through, so the cooldown holds even though Slack failed.
            assert!(check_with(&settings).await?.is_empty());

            // With Slack as the only channel and failing, nothing is delivered and nothing is
            // recorded, so the next check tries again.
            db::table("workflow_lens_alerts").delete().await?;
            settings.mail_to.clear();
            assert!(check_with(&settings).await.is_err());
            assert!(check_with(&settings).await.is_err());
            assert_eq!(http.recorded().len(), 3);
            Ok(())
        })
        .await
    }
}
