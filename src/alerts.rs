//! Alert evaluation (failure spike, overdue runs, stale heartbeat) with cooldown, plus
//! Slack webhook and email delivery under the `laravel` feature.

use std::collections::BTreeMap;

use jiff::{SignedDuration, Timestamp};

use crate::rules::AlertSettings;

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

    alerts
}

#[cfg(feature = "laravel")]
pub use delivery::{check, check_with, tick};

#[cfg(feature = "laravel")]
mod delivery {
    use std::collections::BTreeMap;

    use jiff::Timestamp;
    use laravel::db::{self, col};
    use laravel::http::client;
    use laravel::mail::{self, Mailable, Message};
    use serde_json::json;

    use super::{Alert, Snapshot, evaluate};
    use crate::laravel::{DbSource, active_settings};
    use crate::metrics;
    use crate::rules::AlertSettings;
    use crate::source::Source;

    const ALERTS_TABLE: &str = "workflow_lens_alerts";

    pub(super) struct AlertMail {
        subject: String,
        body: String,
    }

    impl Mailable for AlertMail {
        fn build(&self) -> laravel::Result<Message> {
            Ok(Message::new()
                .subject(&self.subject)
                .text(self.body.clone()))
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
        })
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
    async fn send(alert: &Alert, settings: &AlertSettings) -> (bool, Vec<String>) {
        let (mut delivered, mut errors) = (false, Vec::new());
        let webhook = settings.slack_webhook.trim();
        if !webhook.is_empty() {
            let text = format!("[Workflow Lens] {}\n{}", alert.title, alert.body);
            let posted = client::post(webhook)
                .json(json!({ "text": text }))
                .send()
                .await;
            // The URL holds the webhook's secret, so errors name only the status.
            match posted {
                Ok(response) if response.successful() => delivered = true,
                Ok(response) => {
                    errors.push(format!("Slack webhook answered {}", response.status()));
                }
                Err(_) => errors.push("Slack webhook could not be reached".to_owned()),
            }
        }
        for recipient in settings
            .mail_to
            .split(',')
            .map(str::trim)
            .filter(|r| !r.is_empty())
        {
            let mailed = mail::to(recipient)
                .send(AlertMail {
                    subject: format!("[Workflow Lens] {}", alert.title),
                    body: alert.body.clone(),
                })
                .await;
            match mailed {
                Ok(_) => delivered = true,
                Err(e) => errors.push(format!("mail to {recipient} failed: {e}")),
            }
        }
        (delivered, errors)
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
        };
        assert!(evaluate(&snap, &settings, &BTreeMap::new(), ts(100)).is_empty());
        settings.enabled = true;
        settings.overdue_threshold = 0; // disable overdue alert
        assert!(evaluate(&snap, &settings, &BTreeMap::new(), ts(100)).is_empty());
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
            };
            let sent = check_with(&settings).await?;
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0].key, "failure_spike");
            assert_eq!(http.recorded().len(), 1);
            assert_eq!(mail.sent::<delivery::AlertMail>().len(), 2);

            // Second run inside cooldown sends nothing.
            let again = check_with(&settings).await?;
            assert!(again.is_empty());
            assert_eq!(http.recorded().len(), 1);
            assert_eq!(mail.sent::<delivery::AlertMail>().len(), 2);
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
            assert!(error.contains("answered 500"), "{error}");
            assert!(!error.contains("SECRET"), "{error}");
            assert_eq!(http.recorded().len(), 1);
            assert_eq!(mail.sent::<delivery::AlertMail>().len(), 1);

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
