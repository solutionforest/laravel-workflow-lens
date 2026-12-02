//! 5-minute trend snapshots, pure SVG charts (no JS), and Prometheus exposition.
//!
//! Chart math and Prometheus formatting are pure so they unit-test without a database. Under the
//! `laravel` feature, `migrate` creates the optional `workflow_lens_metrics` and
//! `workflow_lens_alerts` tables and `snapshot` records 5-minute buckets from `workflow_runs`
//! and `workflow_lens_history`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use jiff::{SignedDuration, Timestamp};
use serde::Serialize;

use crate::source::{MetricPoint, MetricSeries, RunRow, WorkflowSummary};
use crate::timeline::human;

/// Width of one metrics bucket in seconds (5 minutes).
pub const BUCKET_SECONDS: i64 = 300;
/// Sentinel workflow name for the aggregate series across all workflows.
pub const ALL_WORKFLOWS: &str = "*";

/// Floor a timestamp to its 5-minute UTC bucket boundary.
#[must_use]
pub fn bucket_start(ts: Timestamp) -> Timestamp {
    let sec = ts.as_second();
    let floored = sec - sec.rem_euclid(BUCKET_SECONDS);
    Timestamp::from_second(floored).unwrap_or(ts)
}

#[derive(Default)]
struct BucketAcc {
    completed: u64,
    failed: u64,
    cancelled: u64,
    durations: Vec<i64>,
}

impl BucketAcc {
    fn add(&mut self, status: &str, duration_ms: i64) {
        match status {
            "completed" => self.completed += 1,
            "failed" => self.failed += 1,
            "cancelled" => self.cancelled += 1,
            _ => return,
        }
        self.durations.push(duration_ms.max(0));
    }

    fn finish(mut self, bucket: Timestamp, workflow: String) -> MetricPoint {
        self.durations.sort_unstable();
        let n = self.durations.len();
        let p95_ms = if n > 0 {
            self.durations[n - n / 20 - 1]
        } else {
            0
        };
        let total = self.completed + self.failed + self.cancelled;
        MetricPoint {
            bucket: bucket.to_string(),
            workflow,
            total,
            completed: self.completed,
            failed: self.failed,
            cancelled: self.cancelled,
            p95_ms,
        }
    }
}

/// Bucket finished `(workflow, status, created_at, finished_at)` tuples into 5-minute points,
/// emitting one row per workflow plus an `"*"` aggregate row per active bucket.
#[must_use]
pub fn aggregate_runs(runs: &[(String, String, Timestamp, Timestamp)]) -> Vec<MetricPoint> {
    let mut accs: BTreeMap<(Timestamp, String), BucketAcc> = BTreeMap::new();
    for (workflow, status, created, finished) in runs {
        if !matches!(status.as_str(), "completed" | "failed" | "cancelled") {
            continue;
        }
        let bucket = bucket_start(*finished);
        let dur = crate::timeline::millis(*finished - *created).max(0);
        accs.entry((bucket, workflow.clone()))
            .or_default()
            .add(status, dur);
        accs.entry((bucket, ALL_WORKFLOWS.to_owned()))
            .or_default()
            .add(status, dur);
    }
    accs.into_iter()
        .map(|((bucket, workflow), acc)| acc.finish(bucket, workflow))
        .collect()
}

/// Build a [`MetricSeries`] on the fly from `RunRow`s when no snapshot table is populated yet.
#[must_use]
pub fn series_from_runs(
    runs: &[RunRow],
    workflow: Option<&str>,
    hours: u32,
    now: Timestamp,
) -> MetricSeries {
    let cutoff = now - SignedDuration::from_hours(i64::from(hours));
    let mut workflows = BTreeSet::new();
    let mut finished = Vec::new();
    for run in runs {
        workflows.insert(run.workflow.clone());
        let Some(done) = run
            .finished_at
            .as_deref()
            .and_then(|t| t.parse::<Timestamp>().ok())
        else {
            continue;
        };
        if done < cutoff {
            continue;
        }
        let created = run.created_at.parse::<Timestamp>().unwrap_or(done);
        finished.push((run.workflow.clone(), run.status.clone(), created, done));
    }
    let target = workflow.unwrap_or(ALL_WORKFLOWS);
    let points = aggregate_runs(&finished)
        .into_iter()
        .filter(|p| p.workflow == target)
        .collect();
    MetricSeries {
        points,
        workflows: workflows.into_iter().collect(),
        from_snapshots: false,
    }
}

/// Everything the Trends page shows for one window.
#[derive(Debug, Serialize)]
pub struct Charts {
    /// Stacked completed, cancelled and failed bars per bucket, as an inline SVG document.
    pub throughput_svg: String,
    /// Failure percentage per bucket, as an inline SVG document.
    pub failure_rate_svg: String,
    /// p95 duration per bucket, as an inline SVG document.
    pub p95_svg: String,
    /// Finished runs in the window.
    pub total_runs: u64,
    /// Of those, completed runs.
    pub completed_runs: u64,
    /// Of those, failed runs.
    pub failed_runs: u64,
    /// Failed runs as a percentage of finished runs; `None` when nothing finished.
    pub failure_rate: Option<f64>,
    /// The newest bucket's p95 duration, readable (`1.4s`).
    pub latest_p95: Option<String>,
    /// The largest bucket p95 duration in the window, readable.
    pub peak_p95: Option<String>,
    /// The most runs that finished in one bucket.
    pub peak_throughput: u64,
    /// How many buckets have data.
    pub bucket_count: usize,
}

/// Render three pure-SVG charts (throughput, failure rate, p95 duration) for `points`.
#[must_use]
pub fn build_charts(points: &[MetricPoint], hours: u32, now: Timestamp) -> Charts {
    let total_runs: u64 = points.iter().map(|p| p.total).sum();
    let completed_runs: u64 = points.iter().map(|p| p.completed).sum();
    let failed_runs: u64 = points.iter().map(|p| p.failed).sum();
    let failure_rate = (total_runs > 0).then(|| failed_runs as f64 * 100.0 / total_runs as f64);
    let peak_throughput = points.iter().map(|p| p.total).max().unwrap_or(0);
    let latest_p95 = points.last().map(|p| human(p.p95_ms));
    let peak_p95_ms = points.iter().map(|p| p.p95_ms).max().unwrap_or(0);
    let peak_p95 = (!points.is_empty()).then(|| human(peak_p95_ms));

    // Align the x-axis to the requested time window ending at the current 5-minute bucket.
    let end = bucket_start(now);
    let start = end - SignedDuration::from_hours(i64::from(hours.max(1)));
    let span = (end - start).as_secs().max(BUCKET_SECONDS) as f64;

    let parsed: Vec<(Timestamp, &MetricPoint)> = points
        .iter()
        .filter_map(|p| p.bucket.parse::<Timestamp>().ok().map(|ts| (ts, p)))
        .filter(|(ts, _)| *ts >= start && *ts <= end + SignedDuration::from_secs(BUCKET_SECONDS))
        .collect();

    let throughput_svg = render_throughput_svg(&parsed, start, end, span, peak_throughput.max(1));
    let failure_rate_svg = render_line_svg(
        &parsed,
        start,
        end,
        span,
        100.0,
        "#f53003",
        "rgba(245,48,3,0.08)",
        |p| {
            if p.total == 0 {
                0.0
            } else {
                p.failed as f64 * 100.0 / p.total as f64
            }
        },
        |v| format!("{v:.0}%"),
        |p, v| {
            format!(
                "{} · {v:.1}% failed ({}/{})",
                short_utc(&p.bucket),
                p.failed,
                p.total
            )
        },
    );
    let max_ms = (peak_p95_ms.max(100)) as f64;
    let p95_svg = render_line_svg(
        &parsed,
        start,
        end,
        span,
        max_ms,
        "#21201c",
        "rgba(33,32,28,0.06)",
        |p| p.p95_ms.max(0) as f64,
        |v| human(round_ms(v)),
        |p, _| format!("{} · p95 {}", short_utc(&p.bucket), human(p.p95_ms)),
    );

    Charts {
        throughput_svg,
        failure_rate_svg,
        p95_svg,
        total_runs,
        completed_runs,
        failed_runs,
        failure_rate,
        latest_p95,
        peak_p95,
        peak_throughput,
        bucket_count: parsed.len(),
    }
}

const W: f64 = 640.0;
const H: f64 = 180.0;
const PAD_L: f64 = 52.0;
const PAD_R: f64 = 16.0;
const PAD_T: f64 = 14.0;
const PAD_B: f64 = 28.0;
const PLOT_W: f64 = W - PAD_L - PAD_R;
const PLOT_H: f64 = H - PAD_T - PAD_B;

fn svg_frame(y_top: &str, y_mid: &str, y_bot: &str, start: Timestamp, end: Timestamp) -> String {
    let mid_y = PAD_T + PLOT_H / 2.0;
    let bot_y = PAD_T + PLOT_H;
    let mid_ts =
        Timestamp::from_second(i64::midpoint(start.as_second(), end.as_second())).unwrap_or(end);
    let mut s = format!(
        "<svg class=\"chart-svg\" viewBox=\"0 0 {W} {H}\" role=\"img\" preserveAspectRatio=\"xMidYMid meet\">"
    );
    // Horizontal rules + Y labels
    for (y, label) in [(PAD_T, y_top), (mid_y, y_mid), (bot_y, y_bot)] {
        let _ = write!(
            s,
            "<line x1=\"{PAD_L}\" y1=\"{y:.1}\" x2=\"{}\" y2=\"{y:.1}\" stroke=\"#e9e8e6\" stroke-width=\"1\"/>",
            W - PAD_R
        );
        let _ = write!(
            s,
            "<text x=\"{}\" y=\"{:.1}\" text-anchor=\"end\" class=\"chart-lbl\">{}</text>",
            PAD_L - 8.0,
            y + 3.5,
            xml_escape(label)
        );
    }
    // X axis start / mid / end UTC labels
    for (x, anchor, ts) in [
        (PAD_L, "start", start),
        (PAD_L + PLOT_W / 2.0, "middle", mid_ts),
        (W - PAD_R, "end", end),
    ] {
        let _ = write!(
            s,
            "<text x=\"{x:.1}\" y=\"{:.1}\" text-anchor=\"{anchor}\" class=\"chart-lbl\">{}</text>",
            H - 8.0,
            short_utc(&ts.to_string())
        );
    }
    s
}

fn render_throughput_svg(
    points: &[(Timestamp, &MetricPoint)],
    start: Timestamp,
    end: Timestamp,
    span: f64,
    max_total: u64,
) -> String {
    let top_label = max_total.to_string();
    let mid_label = (max_total / 2).to_string();
    let mut svg = svg_frame(&top_label, &mid_label, "0", start, end);
    let buckets = (span / BUCKET_SECONDS as f64).max(1.0);
    let bar_w = ((PLOT_W / buckets) * 0.72).clamp(3.0, 18.0);
    let bot_y = PAD_T + PLOT_H;

    for (ts, p) in points {
        let frac = ((*ts - start).as_secs() as f64 / span).clamp(0.0, 1.0);
        let cx = PAD_L + frac * PLOT_W;
        let x = (cx - bar_w / 2.0).clamp(PAD_L, W - PAD_R - bar_w);
        let mut cursor = bot_y;
        let tip = xml_escape(&format!(
            "{} · {} runs ({} ok, {} failed, {} cancelled)",
            short_utc(&p.bucket),
            p.total,
            p.completed,
            p.failed,
            p.cancelled
        ));
        for (count, color) in [
            (p.completed, "#10b981"),
            (p.cancelled, "#a3a3a3"),
            (p.failed, "#f53003"),
        ] {
            if count == 0 {
                continue;
            }
            let h = ((count as f64 / max_total as f64) * PLOT_H).max(2.0);
            let y = (cursor - h).max(PAD_T);
            let actual_h = (cursor - y).max(0.0);
            let _ = write!(
                svg,
                "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{bar_w:.1}\" height=\"{actual_h:.1}\" fill=\"{color}\"><title>{tip}</title></rect>"
            );
            cursor = y;
        }
    }
    svg.push_str("</svg>");
    svg
}

#[allow(clippy::too_many_arguments)]
fn render_line_svg(
    points: &[(Timestamp, &MetricPoint)],
    start: Timestamp,
    end: Timestamp,
    span: f64,
    max_val: f64,
    stroke: &str,
    fill: &str,
    value_of: impl Fn(&MetricPoint) -> f64,
    format_axis: impl Fn(f64) -> String,
    format_tip: impl Fn(&MetricPoint, f64) -> String,
) -> String {
    let mut svg = svg_frame(
        &format_axis(max_val),
        &format_axis(max_val / 2.0),
        &format_axis(0.0),
        start,
        end,
    );
    if points.is_empty() {
        svg.push_str("</svg>");
        return svg;
    }
    let bot_y = PAD_T + PLOT_H;
    let mut coords = Vec::with_capacity(points.len());
    for (ts, p) in points {
        let frac = ((*ts - start).as_secs() as f64 / span).clamp(0.0, 1.0);
        let x = PAD_L + frac * PLOT_W;
        let val = value_of(p).clamp(0.0, max_val);
        let y = bot_y - (val / max_val) * PLOT_H;
        coords.push((x, y, *p, val));
    }
    if coords.len() >= 2 {
        let mut poly = String::new();
        for (i, (x, y, _, _)) in coords.iter().enumerate() {
            if i > 0 {
                poly.push(' ');
            }
            let _ = write!(poly, "{x:.1},{y:.1}");
        }
        let first_x = coords[0].0;
        let last_x = coords[coords.len() - 1].0;
        let _ = write!(
            svg,
            "<polygon points=\"{first_x:.1},{bot_y:.1} {poly} {last_x:.1},{bot_y:.1}\" fill=\"{fill}\"/>"
        );
        let _ = write!(
            svg,
            "<polyline points=\"{poly}\" fill=\"none\" stroke=\"{stroke}\" stroke-width=\"1.75\" stroke-linejoin=\"miter\"/>"
        );
    }
    for (x, y, p, val) in coords {
        let tip = xml_escape(&format_tip(p, val));
        let _ = write!(
            svg,
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"5\" height=\"5\" fill=\"{stroke}\"><title>{tip}</title></rect>",
            x - 2.5,
            y - 2.5
        );
    }
    svg.push_str("</svg>");
    svg
}

/// A chart axis value in milliseconds, rounded. Axis values come from stored `i64` durations.
#[allow(
    clippy::cast_possible_truncation,
    reason = "the value is at most an i64 duration"
)]
fn round_ms(value: f64) -> i64 {
    value.round() as i64
}

fn short_utc(iso: &str) -> String {
    // "2026-12-02T10:25:00Z" -> "12-02 10:25"
    if iso.len() >= 16 {
        format!("{} {}", &iso[5..10], &iso[11..16])
    } else {
        iso.to_owned()
    }
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Format current dashboard health and per-workflow stats in Prometheus 0.0.4 text format.
#[must_use]
pub fn prometheus(
    status_counts: &[(&str, usize)],
    overdue: usize,
    lease_lost: usize,
    heartbeat_age_secs: Option<i64>,
    workflows: &[WorkflowSummary],
) -> String {
    let mut out = String::new();
    out.push_str("# HELP workflow_lens_runs Current sampled workflow runs by status.\n");
    out.push_str("# TYPE workflow_lens_runs gauge\n");
    for (status, count) in status_counts {
        let _ = writeln!(
            out,
            "workflow_lens_runs{{status=\"{}\"}} {count}",
            prom_escape(status)
        );
    }

    out.push_str(
        "# HELP workflow_lens_overdue_runs Unfinished runs past the overdue grace period.\n",
    );
    out.push_str("# TYPE workflow_lens_overdue_runs gauge\n");
    let _ = writeln!(out, "workflow_lens_overdue_runs {overdue}");

    out.push_str(
        "# HELP workflow_lens_lease_lost_runs Running runs whose worker lease has expired.\n",
    );
    out.push_str("# TYPE workflow_lens_lease_lost_runs gauge\n");
    let _ = writeln!(out, "workflow_lens_lease_lost_runs {lease_lost}");

    out.push_str("# HELP workflow_lens_recover_heartbeat_age_seconds Seconds since last workflow:recover heartbeat (-1 if never reported).\n");
    out.push_str("# TYPE workflow_lens_recover_heartbeat_age_seconds gauge\n");
    let _ = writeln!(
        out,
        "workflow_lens_recover_heartbeat_age_seconds {}",
        heartbeat_age_secs.unwrap_or(-1)
    );

    if !workflows.is_empty() {
        out.push_str("# HELP workflow_lens_workflow_runs Total sampled runs per workflow.\n");
        out.push_str("# TYPE workflow_lens_workflow_runs gauge\n");
        for w in workflows {
            let _ = writeln!(
                out,
                "workflow_lens_workflow_runs{{workflow=\"{}\"}} {}",
                prom_escape(&w.workflow),
                w.total
            );
        }

        out.push_str("# HELP workflow_lens_workflow_success_ratio Share of finished runs that completed (0..1).\n");
        out.push_str("# TYPE workflow_lens_workflow_success_ratio gauge\n");
        for w in workflows {
            if let Some(rate) = w.success_rate {
                let _ = writeln!(
                    out,
                    "workflow_lens_workflow_success_ratio{{workflow=\"{}\"}} {:.4}",
                    prom_escape(&w.workflow),
                    rate / 100.0
                );
            }
        }

        out.push_str("# HELP workflow_lens_workflow_p95_duration_ms Elapsed p95 duration in milliseconds per workflow.\n");
        out.push_str("# TYPE workflow_lens_workflow_p95_duration_ms gauge\n");
        for w in workflows {
            if let Some(p95) = w.p95_ms {
                let _ = writeln!(
                    out,
                    "workflow_lens_workflow_p95_duration_ms{{workflow=\"{}\"}} {p95}",
                    prom_escape(&w.workflow)
                );
            }
        }
    }
    out
}

fn prom_escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

#[cfg(feature = "laravel")]
pub(crate) use store::load;
#[cfg(feature = "laravel")]
pub use store::{migrate, snapshot, snapshot_since};

#[cfg(feature = "laravel")]
mod store {
    use std::collections::BTreeSet;

    use jiff::{SignedDuration, Timestamp};
    use laravel::db::{self, AnyConnection, col, exists};

    use super::{ALL_WORKFLOWS, aggregate_runs};
    use crate::source::{MetricPoint, MetricSeries, WORKFLOW_SAMPLE};
    use crate::timeline::to_i64;

    /// One stored bucket: time, workflow, total, completed, failed, cancelled and p95 ms.
    type PointTuple = (Timestamp, String, i64, i64, i64, i64, i64);

    pub(crate) const METRICS_TABLE: &str = "workflow_lens_metrics";
    pub(crate) const ALERTS_TABLE: &str = "workflow_lens_alerts";
    const HISTORY_TABLE: &str = "workflow_lens_history";
    const TERMINAL: [&str; 3] = ["completed", "failed", "cancelled"];

    /// Create the optional `workflow_lens_metrics` and `workflow_lens_alerts` tables.
    /// Call from an application migration.
    ///
    /// Create the `workflow_lens_metrics` snapshot table and the `workflow_lens_alerts` cooldown table.
    /// Call from an application migration.
    ///
    /// # Errors
    ///
    /// Fails if the schema can't be read or a table can't be created.
    pub async fn migrate(connection: &AnyConnection) -> laravel::Result<()> {
        if !connection.schema().has_table(METRICS_TABLE).await? {
            connection
                .schema()
                .create(METRICS_TABLE, |table| {
                    table.id();
                    table.timestamp("bucket");
                    table.string("workflow").length(191);
                    table.big_integer("total");
                    table.big_integer("completed");
                    table.big_integer("failed");
                    table.big_integer("cancelled");
                    table.big_integer("p95_ms");
                    table.unique(["bucket", "workflow"]);
                    table.index(["workflow", "bucket"]);
                })
                .await?;
        }
        if !connection.schema().has_table(ALERTS_TABLE).await? {
            connection
                .schema()
                .create(ALERTS_TABLE, |table| {
                    table.string("alert_key").length(191).primary();
                    table.timestamp("last_sent_at");
                    table.text("last_detail").nullable();
                })
                .await?;
        }
        Ok(())
    }

    pub(crate) async fn installed() -> laravel::Result<bool> {
        db::default_connection()?
            .schema()
            .has_table(METRICS_TABLE)
            .await
    }

    /// Store the 5-minute buckets of runs that finished in the last hour, rewriting ones a missed
    /// tick left incomplete. Returns how many buckets it wrote. To run it every five minutes,
    /// schedule [`crate::alerts::tick`], which calls it and then checks alerts (alerts stay off
    /// until they are enabled in Settings):
    ///
    /// ```no_run
    /// laravel::Application::configure().with_schedule(|schedule, _| {
    ///     schedule.call(laravel_workflow_lens::alerts::tick).every_five_minutes();
    /// });
    /// ```
    ///
    /// # Errors
    ///
    /// As [`snapshot_since`].
    pub async fn snapshot() -> laravel::Result<usize> {
        snapshot_since(Timestamp::now() - SignedDuration::from_hours(1)).await
    }

    /// Store the 5-minute buckets of runs that finished since `since`. Returns how many it wrote;
    /// 0 when the table isn't installed.
    ///
    /// # Errors
    ///
    /// Fails if the runs can't be read or a bucket can't be written.
    pub async fn snapshot_since(since: Timestamp) -> laravel::Result<usize> {
        if !installed().await? {
            return Ok(0);
        }
        let runs_table = crate::laravel::runs_table();
        let rows = finished_runs(runs_table, since).await?;
        let points = aggregate_runs(&rows);
        for p in &points {
            let Ok(bucket) = p.bucket.parse::<Timestamp>() else {
                continue;
            };
            let values = db::values! {
                total: to_i64(p.total),
                completed: to_i64(p.completed),
                failed: to_i64(p.failed),
                cancelled: to_i64(p.cancelled),
                p95_ms: p.p95_ms,
            };
            let insert = values
                .clone()
                .set("bucket", bucket)
                .set("workflow", p.workflow.as_str());
            if db::table(METRICS_TABLE).insert_or_ignore(insert).await? == 0 {
                db::table(METRICS_TABLE)
                    .filter(col("bucket").eq(bucket) & col("workflow").eq(p.workflow.as_str()))
                    .update(values)
                    .await?;
            }
        }
        Ok(points.len())
    }

    async fn finished_runs(
        runs_table: &str,
        since: Timestamp,
    ) -> laravel::Result<Vec<(String, String, Timestamp, Timestamp)>> {
        let cols = ["workflow", "status", "created_at", "finished_at"];
        let live = db::table(runs_table)
            .select(cols)
            .filter(col("status").is_in(TERMINAL) & col("finished_at").ge(since));
        let query = if db::default_connection()?
            .schema()
            .has_table(HISTORY_TABLE)
            .await?
        {
            let live_exists = db::table(runs_table)
                .filter(col(format!("{runs_table}.id")).eq(col(format!("{HISTORY_TABLE}.id"))));
            let archive = db::table(HISTORY_TABLE)
                .select(cols)
                .filter(!exists(live_exists) & col("finished_at").ge(since));
            db::union_all([live, archive])
        } else {
            live
        };
        let rows: Vec<(String, String, Timestamp, Option<Timestamp>)> = query
            .order_by(col("finished_at").desc())
            .limit(WORKFLOW_SAMPLE as u64)
            .get()
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|(w, s, created, finished)| Some((w, s, created, finished?)))
            .collect())
    }

    pub(crate) async fn load(
        runs_table: &str,
        workflow: Option<&str>,
        hours: u32,
    ) -> laravel::Result<MetricSeries> {
        let since = Timestamp::now() - SignedDuration::from_hours(i64::from(hours.max(1)));
        let target = workflow.unwrap_or(ALL_WORKFLOWS);

        if installed().await? {
            let names: Vec<String> = db::table(METRICS_TABLE)
                .filter(col("bucket").ge(since) & col("workflow").ne(ALL_WORKFLOWS))
                .order_by(col("workflow"))
                .pluck("workflow")
                .await?;
            let mut workflows: BTreeSet<String> = names.into_iter().collect();
            let rows: Vec<PointTuple> = db::table(METRICS_TABLE)
                .select([
                    "bucket",
                    "workflow",
                    "total",
                    "completed",
                    "failed",
                    "cancelled",
                    "p95_ms",
                ])
                .filter(col("workflow").eq(target) & col("bucket").ge(since))
                .order_by(col("bucket"))
                .limit(2500)
                .get()
                .await?;
            if !rows.is_empty() || !workflows.is_empty() {
                if let Some(w) = workflow {
                    workflows.insert(w.to_owned());
                }
                let points = rows
                    .into_iter()
                    .map(
                        |(bucket, wf, total, completed, failed, cancelled, p95_ms)| MetricPoint {
                            bucket: bucket.to_string(),
                            workflow: wf,
                            total: total.max(0).unsigned_abs(),
                            completed: completed.max(0).unsigned_abs(),
                            failed: failed.max(0).unsigned_abs(),
                            cancelled: cancelled.max(0).unsigned_abs(),
                            p95_ms: p95_ms.max(0),
                        },
                    )
                    .collect();
                return Ok(MetricSeries {
                    points,
                    workflows: workflows.into_iter().collect(),
                    from_snapshots: true,
                });
            }
        }

        // Fallback when snapshots aren't populated yet: aggregate recent finished runs directly.
        let rows = finished_runs(runs_table, since).await?;
        let mut workflows: BTreeSet<String> = rows.iter().map(|(w, _, _, _)| w.clone()).collect();
        if let Some(w) = workflow {
            workflows.insert(w.to_owned());
        }
        let points = aggregate_runs(&rows)
            .into_iter()
            .filter(|p| p.workflow == target)
            .collect();
        Ok(MetricSeries {
            points,
            workflows: workflows.into_iter().collect(),
            from_snapshots: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(sec: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + sec).unwrap()
    }

    #[test]
    fn buckets_floor_to_five_minutes_and_compute_p95() {
        let b = bucket_start(ts(170));
        assert_eq!(b.as_second() % BUCKET_SECONDS, 0);

        let points = aggregate_runs(&[
            ("order".into(), "completed".into(), ts(0), ts(10)),
            ("order".into(), "failed".into(), ts(10), ts(50)),
            ("email".into(), "completed".into(), ts(20), ts(25)),
        ]);
        let all = points.iter().find(|p| p.workflow == ALL_WORKFLOWS).unwrap();
        assert_eq!(
            (all.total, all.completed, all.failed, all.cancelled),
            (3, 2, 1, 0)
        );
        assert_eq!(all.p95_ms, 40_000);
        let order = points.iter().find(|p| p.workflow == "order").unwrap();
        assert_eq!((order.total, order.failed), (2, 1));
    }

    #[test]
    fn charts_render_pure_svg_without_scripts() {
        let now = ts(3600);
        let points = vec![
            MetricPoint {
                bucket: bucket_start(ts(3000)).to_string(),
                workflow: ALL_WORKFLOWS.into(),
                total: 10,
                completed: 8,
                failed: 2,
                cancelled: 0,
                p95_ms: 1200,
            },
            MetricPoint {
                bucket: bucket_start(ts(3300)).to_string(),
                workflow: ALL_WORKFLOWS.into(),
                total: 5,
                completed: 5,
                failed: 0,
                cancelled: 0,
                p95_ms: 400,
            },
        ];
        let charts = build_charts(&points, 1, now);
        assert_eq!(charts.total_runs, 15);
        assert_eq!(charts.failed_runs, 2);
        assert_eq!(charts.peak_throughput, 10);
        assert!(charts.throughput_svg.contains("<svg") && charts.throughput_svg.contains("<rect"));
        assert!(charts.failure_rate_svg.contains("<polyline"));
        assert!(charts.p95_svg.contains("<polyline"));
        assert!(!charts.throughput_svg.contains("<script"));
    }

    #[test]
    fn prometheus_formats_and_escapes_labels() {
        let text = prometheus(
            &[("completed", 12), ("failed", 2)],
            3,
            1,
            Some(95),
            &[WorkflowSummary {
                workflow: "order.\"v1\"".into(),
                total: 14,
                success_rate: Some(85.714),
                average_ms: Some(250.0),
                p95_ms: Some(900),
                latest_failure: None,
            }],
        );
        assert!(text.contains("workflow_lens_runs{status=\"completed\"} 12\n"));
        assert!(text.contains("workflow_lens_overdue_runs 3\n"));
        assert!(text.contains("workflow_lens_lease_lost_runs 1\n"));
        assert!(text.contains("workflow_lens_recover_heartbeat_age_seconds 95\n"));
        assert!(text.contains("workflow_lens_workflow_runs{workflow=\"order.\\\"v1\\\"\"} 14\n"));
        assert!(text.contains(
            "workflow_lens_workflow_p95_duration_ms{workflow=\"order.\\\"v1\\\"\"} 900\n"
        ));
    }

    #[cfg(any(feature = "sqlite", feature = "mysql", feature = "postgres"))]
    #[tokio::test]
    async fn snapshot_persists_and_loads_across_databases() -> laravel::Result<()> {
        use laravel::db;
        use laravel::queue::Queueable;
        use laravel::testing::RunsWorkflows;
        use laravel::workflow::{Run, workflow};

        #[derive(Queueable)]
        struct MetricJob;

        #[workflow(name = "metrics.test")]
        impl MetricJob {
            async fn handle(self, run: &Run) -> laravel::Result<()> {
                run.step("work", async { Ok::<_, laravel::Error>(()) })
                    .await
            }
        }

        let (builder, _guard) = crate::test_db::builder().await;
        let app = builder.create();
        app.scope(async || crate::test_db::fresh().await).await?;
        let _ = app.workflow(MetricJob).await;

        app.scope(async || {
            let conn = db::default_connection()?;
            // Before migration: fallback reads live runs and snapshot is a no-op.
            assert_eq!(snapshot().await?, 0);
            let live = load("workflow_runs", None, 1).await?;
            assert!(!live.from_snapshots);
            assert_eq!(live.points.iter().map(|p| p.total).sum::<u64>(), 1);

            // Idempotent migration + snapshot + load from table.
            migrate(&conn).await?;
            migrate(&conn).await?;
            let written = snapshot().await?;
            assert_eq!(written, 2); // "metrics.test" + "*"
            let stored = load("workflow_runs", Some("metrics.test"), 1).await?;
            assert!(stored.from_snapshots);
            assert_eq!(stored.points.len(), 1);
            assert_eq!(stored.points[0].completed, 1);
            // Re-running snapshot updates idempotently without duplicating rows.
            assert_eq!(snapshot().await?, 2);
            let again = load("workflow_runs", Some("metrics.test"), 1).await?;
            assert_eq!(again.points.len(), 1);
            Ok(())
        })
        .await
    }
}
