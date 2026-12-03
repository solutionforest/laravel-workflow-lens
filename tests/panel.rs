//! The panel end to end over a fake [`Source`]: routing, rendering, access rules and actions.
#![allow(clippy::unwrap_used, clippy::missing_panics_doc)] // Test helpers: a panic is a clear failure.
use laravel_workflow_lens::payload::Payload;

use laravel_workflow_lens::queues::QueueFacts;
use laravel_workflow_lens::source::{
    AuditEntry, BoxFuture, BulkProgress, BulkRequest, HistoryRow, RunDetail, SourceResult,
};
use laravel_workflow_lens::*;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

type Log = Arc<Mutex<Vec<String>>>;
struct Fake(Vec<RunRow>, Log);

fn row(id: &str, wf: &str, status: &str) -> RunRow {
    RunRow {
        id: id.into(),
        workflow: wf.into(),
        status: status.into(),
        error: (status == "failed").then(|| "boom <b>".into()),
        wake_at: None,
        created_at: "2026-12-02T03:00:00Z".into(),
        finished_at: None,
        waiting_for: if status == "waiting" {
            vec!["approve".into()]
        } else {
            vec![]
        },
    }
}

impl Source for Fake {
    fn runs(&self, q: RunQuery) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        let out = self
            .0
            .iter()
            .filter(|r| {
                q.status.as_ref().is_none_or(|s| &r.status == s)
                    && q.workflow.as_ref().is_none_or(|w| &r.workflow == w)
            })
            .take(q.limit)
            .cloned()
            .collect();
        Box::pin(async move { Ok(out) })
    }
    fn run(&self, id: &str) -> BoxFuture<'_, SourceResult<Option<RunDetail>>> {
        let step = StepRow {
            kind: "step".into(),
            name: "charge".into(),
            status: "failed".into(),
            tries: 3,
            output: None,
            error: Some("declined".into()),
            wake_at: None,
            started_at: Some("2026-12-02T03:00:00Z".into()),
            finished_at: Some("2026-12-02T03:00:01Z".into()),
            timed_out: false,
        };
        let found = self
            .0
            .iter()
            .find(|r| r.id == id)
            .cloned()
            .map(|r| (r, vec![step]));
        Box::pin(async move { Ok(found) })
    }
    /// `pruned-1` is a run Laravel pruned; only its history summary is left.
    fn archived_run(&self, id: &str) -> BoxFuture<'_, SourceResult<Option<HistoryRow>>> {
        let found = (id == "pruned-1").then(|| HistoryRow {
            run: row("pruned-1", "order", "failed"),
            archived_steps: Some(2),
        });
        Box::pin(async move { Ok(found) })
    }
    fn overdue(&self) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        Box::pin(async { Ok(vec![]) })
    }
    fn cancel(&self, id: &str, _reason: &str) -> BoxFuture<'_, SourceResult<bool>> {
        self.1.lock().unwrap().push(format!("cancel {id}"));
        Box::pin(async { Ok(true) })
    }
    fn retry(&self, id: &str) -> BoxFuture<'_, SourceResult<bool>> {
        let ok = self.0.iter().any(|r| r.id == id && r.status == "failed");
        if ok {
            self.1.lock().unwrap().push(format!("retry {id}"));
        }
        Box::pin(async move { Ok(ok) })
    }
    fn resume(&self, token: &str, json: &str) -> BoxFuture<'_, SourceResult<bool>> {
        self.1
            .lock()
            .unwrap()
            .push(format!("resume {token} {json}"));
        Box::pin(async { Ok(true) })
    }
}

fn runs() -> Vec<RunRow> {
    vec![
        row("aaaaaaaa-1", "order", "completed"),
        row("bbbbbbbb-2", "order", "failed"),
        row("cccccccc-3", "email", "waiting"),
    ]
}

fn panel() -> Panel {
    Panel::new(
        "/workflows",
        "workflow_runs",
        "workflow_steps",
        Arc::new(Fake(runs(), Log::default())),
        Box::new(MemorySettings::default()),
    )
}

/// A panel with read-only off, plus the log of actions the source received.
fn writable() -> (Panel, Log) {
    let log = Log::default();
    let store = MemorySettings::default();
    store
        .save(&Settings {
            read_only: false,
            ..Settings::default()
        })
        .unwrap();
    (
        Panel::new(
            "/workflows",
            "workflow_runs",
            "workflow_steps",
            Arc::new(Fake(runs(), log.clone())),
            Box::new(store),
        ),
        log,
    )
}

fn act(path: &str, form: &[(&str, &str)], htmx: bool) -> Req {
    Req {
        actor: Actor::anonymous(),
        method: "POST".into(),
        path: path.into(),
        query: BTreeMap::new(),
        form: form
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        ip: "127.0.0.1".parse().unwrap(),
        htmx,
    }
}

fn get(path: &str, ip: &str) -> Req {
    Req {
        actor: Actor::anonymous(),
        method: "GET".into(),
        path: path.into(),
        query: BTreeMap::new(),
        form: BTreeMap::new(),
        ip: ip.parse().unwrap(),
        htmx: false,
    }
}

#[tokio::test]
async fn dashboard_shows_counts_for_allowed_ip() {
    let r = panel().handle(get("/", "127.0.0.1")).await;
    assert_eq!(r.status, 200);
    assert!(
        r.body.contains("completed") && r.body.contains("/workflows/runs"),
        "{}",
        r.body
    );
}

#[tokio::test]
async fn blocked_ip_gets_403() {
    assert_eq!(panel().handle(get("/", "8.8.8.8")).await.status, 403);
}

#[tokio::test]
async fn runs_filter_by_status_and_escape_errors() {
    let mut req = get("/runs/rows", "127.0.0.1");
    req.query.insert("status".into(), "failed".into());
    let r = panel().handle(req).await;
    assert!(r.body.contains("bbbbbbbb") && !r.body.contains("aaaaaaaa"));
    assert!(
        r.body.contains("boom &lt;b&gt;"),
        "error text must be escaped: {}",
        r.body
    );
}

#[tokio::test]
async fn run_detail_shows_timeline_and_404s_unknown() {
    let p = panel();
    let r = p.handle(get("/runs/bbbbbbbb-2", "127.0.0.1")).await;
    assert!(r.body.contains("charge") && r.body.contains("declined"));
    assert_eq!(p.handle(get("/runs/nope", "127.0.0.1")).await.status, 404);
}

fn post(rules: &str, enabled: bool, htmx: bool, ip: &str) -> Req {
    let mut form = BTreeMap::new();
    form.insert("rules".into(), rules.into());
    if enabled {
        form.insert("enabled".into(), "1".into());
    }
    Req {
        actor: Actor::anonymous(),
        method: "POST".into(),
        path: "/settings".into(),
        query: BTreeMap::new(),
        form,
        ip: ip.parse().unwrap(),
        htmx,
    }
}

#[tokio::test]
async fn settings_save_requires_htmx_header() {
    assert_eq!(
        panel()
            .handle(post("allow 127.0.0.1", true, false, "127.0.0.1"))
            .await
            .status,
        403
    );
}

#[tokio::test]
async fn settings_refuses_self_lockout_and_bad_rules() {
    let p = panel();
    let r = p
        .handle(post("allow 10.0.0.0/8", true, true, "127.0.0.1"))
        .await;
    assert!(r.body.contains("block your own IP"));
    assert!(
        p.settings().rules.iter().any(|r| r.cidr == "127.0.0.1/32"),
        "unchanged"
    );
    let r = p
        .handle(post("allow not-an-ip", true, true, "127.0.0.1"))
        .await;
    assert!(r.body.contains("not an IP"));
}

#[tokio::test]
async fn disabling_pauses_dashboard_but_settings_stay_reachable() {
    let p = panel();
    let r = p
        .handle(post("allow 127.0.0.1", false, true, "127.0.0.1"))
        .await;
    assert!(r.body.contains("Saved."));
    assert_eq!(p.handle(get("/", "127.0.0.1")).await.status, 404);
    assert_eq!(p.handle(get("/settings", "127.0.0.1")).await.status, 200);
    p.handle(post("allow 127.0.0.1", true, true, "127.0.0.1"))
        .await;
    assert_eq!(p.handle(get("/", "127.0.0.1")).await.status, 200);
}

#[tokio::test]
async fn new_rule_takes_effect_immediately() {
    let p = panel();
    p.handle(post(
        "allow 127.0.0.1\nallow 10.0.0.0/8",
        true,
        true,
        "127.0.0.1",
    ))
    .await;
    assert_eq!(p.handle(get("/", "10.2.2.2")).await.status, 200);
}

#[tokio::test]
async fn actions_are_refused_in_read_only_mode_and_without_htmx() {
    let p = panel();
    assert_eq!(
        p.handle(act("/runs/bbbbbbbb-2/retry", &[], true))
            .await
            .status,
        403
    );
    let (p, log) = writable();
    assert_eq!(
        p.handle(act("/runs/bbbbbbbb-2/retry", &[], false))
            .await
            .status,
        403
    );
    assert!(log.lock().unwrap().is_empty());
}

#[tokio::test]
async fn retry_and_cancel_reach_the_source() {
    let (p, log) = writable();
    let r = p.handle(act("/runs/bbbbbbbb-2/retry", &[], true)).await;
    assert!(r.body.contains("retry: done"), "{}", r.body);
    let r = p.handle(act("/runs/aaaaaaaa-1/retry", &[], true)).await;
    assert!(r.body.contains("not applicable"));
    p.handle(act("/runs/cccccccc-3/cancel", &[], true)).await;
    assert_eq!(
        *log.lock().unwrap(),
        vec!["retry bbbbbbbb-2", "cancel cccccccc-3"]
    );
}

#[tokio::test]
async fn resume_validates_token_and_json() {
    let (p, log) = writable();
    let r = p
        .handle(act(
            "/runs/cccccccc-3/resume",
            &[("token", "approve"), ("value", "{bad")],
            true,
        ))
        .await;
    assert!(r.body.contains("valid JSON"));
    let r = p
        .handle(act(
            "/runs/cccccccc-3/resume",
            &[("token", ""), ("value", "true")],
            true,
        ))
        .await;
    assert!(r.body.contains("token is required"));
    p.handle(act(
        "/runs/cccccccc-3/resume",
        &[("token", "approve"), ("value", "true")],
        true,
    ))
    .await;
    assert_eq!(*log.lock().unwrap(), vec!["resume approve true"]);
}

#[tokio::test]
async fn bulk_applies_to_each_id_and_reports_counts() {
    let (p, log) = writable();
    let r = p
        .handle(act(
            "/runs/bulk",
            &[("action", "retry"), ("ids", "bbbbbbbb-2,aaaaaaaa-1")],
            true,
        ))
        .await;
    assert!(r.body.contains("retry: 1 done, 1 skipped"), "{}", r.body);
    assert_eq!(*log.lock().unwrap(), vec!["retry bbbbbbbb-2"]);
    assert_eq!(
        p.handle(act(
            "/runs/bulk",
            &[("action", "resume"), ("ids", "x")],
            true
        ))
        .await
        .status,
        400
    );
}

#[tokio::test]
async fn detail_shows_buttons_only_when_writable() {
    let ro = panel().handle(get("/runs/bbbbbbbb-2", "127.0.0.1")).await;
    assert!(ro.body.contains("Read-only mode") && !ro.body.contains(">Retry<"));
    let (p, _) = writable();
    assert!(
        p.handle(get("/runs/bbbbbbbb-2", "127.0.0.1"))
            .await
            .body
            .contains(">Retry<")
    );
    assert!(
        p.handle(get("/runs/cccccccc-3", "127.0.0.1"))
            .await
            .body
            .contains("name=\"token\"")
    );
}

#[tokio::test]
async fn runs_page_renders_with_filters() {
    let mut req = get("/runs", "127.0.0.1");
    req.query.insert("workflow".into(), "a&b".into());
    let r = panel().handle(req).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("workflow=a%26b"));
}

#[tokio::test]
async fn workflow_catalog_links_to_run_history() {
    let resp = panel().handle(get("/catalog", "127.0.0.1")).await;
    assert_eq!(resp.status, 200, "{}", resp.body);
    assert!(resp.body.contains("/workflows/runs?workflow=order"));
    assert!(resp.body.contains("50.0%"));
}

#[tokio::test]
async fn run_history_pages_preserve_filters_and_reject_bad_dates() {
    let rows = (1..=51)
        .rev()
        .map(|n| row(&format!("run-{n:03}"), "order", "completed"))
        .collect();
    let panel = Panel::new(
        "/workflows",
        "workflow_runs",
        "workflow_steps",
        Arc::new(Fake(rows, Log::default())),
        Box::new(MemorySettings::default()),
    );
    let mut req = get("/runs", "127.0.0.1");
    req.query.extend([
        ("from".into(), "2026-12-02".into()),
        ("through".into(), "2026-12-02".into()),
        ("search".into(), "run-".into()),
    ]);
    let first = panel.handle(req.clone()).await;
    assert_eq!(first.status, 200, "{}", first.body);
    assert!(first.body.contains("search=run-&amp;page=2"));
    assert!(!first.body.contains("run-001"));

    req.query.insert("page".into(), "2".into());
    let last = panel.handle(req.clone()).await;
    assert_eq!(last.status, 200, "{}", last.body);
    assert!(last.body.contains("run-001"));
    assert!(last.body.contains("search=run-&amp;page=1"));
    assert!(!last.body.contains(">Next<"));

    req.query.insert("through".into(), "2026-12-01".into());
    assert_eq!(panel.handle(req).await.status, 400);
}

#[tokio::test]
async fn stylesheet_with_embedded_fonts_is_served_even_when_disabled() {
    let p = panel();
    let page = p.handle(get("/", "127.0.0.1")).await;
    assert!(page.body.contains("/workflows/assets/lens.css"));

    p.handle(post("allow 127.0.0.1", false, true, "127.0.0.1"))
        .await;
    let css = p.handle(get("/assets/lens.css", "127.0.0.1")).await;
    assert_eq!(css.status, 200);
    assert_eq!(css.content_type, "text/css; charset=utf-8");
    assert!(css.body.contains("font-family:\"Instrument Sans\""));
    assert!(css.body.contains("data:font/woff2;base64,"));
    assert!(
        !css.body.contains("https://"),
        "fonts must not load from a CDN"
    );
    // Assets are not a way around the blocked IP rules.
    assert_eq!(
        p.handle(get("/assets/lens.css", "10.9.9.9")).await.status,
        403
    );
}

#[tokio::test]
async fn live_runs_are_not_labelled_archived() {
    let r = panel().handle(get("/", "127.0.0.1")).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(
        r.body.contains("failed") && !r.body.contains(">Archived<"),
        "{}",
        r.body
    );
}

#[tokio::test]
async fn run_page_draws_the_timeline_and_refreshes_only_unfinished_runs() {
    let p = panel();
    let done = p.handle(get("/runs/bbbbbbbb-2", "127.0.0.1")).await.body;
    assert!(
        done.contains("class=\"track\"") && done.contains("1.0s"),
        "{done}"
    );
    assert!(!done.contains("hx-trigger=\"every 3s [window.lensIdle()]\""));

    let live = p.handle(get("/runs/cccccccc-3/live", "127.0.0.1")).await;
    assert_eq!(live.status, 200);
    assert!(live.body.contains("hx-select=\"#run\""));
    // The fake's completed run belongs to another workflow, so there is no expected path.
    assert!(!live.body.contains("Expected path"));
}

#[tokio::test]
async fn failed_run_is_compared_with_the_latest_completed_run() {
    let r = panel().handle(get("/runs/bbbbbbbb-2", "127.0.0.1")).await;
    assert!(r.body.contains("Expected path"), "{}", r.body);
    // The fake completed run has the same single step, so there are no greyed upcoming entries.
    assert!(!r.body.contains("Greyed entries"), "{}", r.body);
}

#[tokio::test]
async fn paused_board_has_three_tabs() {
    // The fake's runs all record one failed step, so no entry is pending.
    let r = panel().handle(get("/paused", "127.0.0.1")).await;
    assert_eq!(r.status, 200, "{}", r.body);
    for tab in [
        "Sleeping",
        "Waiting for token",
        "Backoff",
        "No runs are sleeping.",
    ] {
        assert!(r.body.contains(tab), "{tab}: {}", r.body);
    }
    assert!(!r.body.contains("role=\"alert\""));
}

/// One run waiting on a token, and one overdue run.
struct Stuck;

impl Source for Stuck {
    fn runs(&self, q: RunQuery) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        let waiting = q.status.as_deref() != Some("pending");
        Box::pin(async move {
            Ok(if waiting {
                vec![row("stuck-run-1", "approval", "waiting")]
            } else {
                vec![]
            })
        })
    }
    fn run(&self, id: &str) -> BoxFuture<'_, SourceResult<Option<RunDetail>>> {
        let run = row(id, "approval", "waiting");
        let step = StepRow {
            kind: "wait".into(),
            name: "approve.1".into(),
            status: "pending".into(),
            tries: 0,
            output: None,
            error: None,
            wake_at: None,
            started_at: Some("2026-12-02T03:00:00Z".into()),
            finished_at: None,
            timed_out: false,
        };
        Box::pin(async move { Ok(Some((run, vec![step]))) })
    }
    fn overdue(&self) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        Box::pin(async { Ok(vec![row("late-run-1", "drip", "waiting")]) })
    }
    fn cancel(&self, _: &str, _: &str) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async { Ok(false) })
    }
    fn retry(&self, _: &str) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async { Ok(false) })
    }
    fn resume(&self, _: &str, _: &str) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async { Ok(false) })
    }
}

fn stuck(read_only: bool) -> Panel {
    let store = MemorySettings::default();
    store
        .save(&Settings {
            read_only,
            ..Settings::default()
        })
        .unwrap();
    Panel::new(
        "/workflows",
        "workflow_runs",
        "workflow_steps",
        Arc::new(Stuck),
        Box::new(store),
    )
}

#[tokio::test]
async fn overdue_runs_raise_the_red_banner_on_dashboard_and_board() {
    for path in ["/", "/partials/stats", "/paused"] {
        let r = stuck(true).handle(get(path, "127.0.0.1")).await;
        assert!(r.body.contains("role=\"alert\""), "{path}: {}", r.body);
        assert!(r.body.contains("1 overdue run<"), "{path}");
    }
}

#[tokio::test]
async fn waiting_tab_offers_resume_only_when_writable() {
    let mut req = get("/paused", "127.0.0.1");
    req.query.insert("tab".into(), "waiting".into());
    let writable = stuck(false).handle(req.clone()).await.body;
    assert!(writable.contains("approve.1") && writable.contains("name=\"token\""));
    // The overdue table never offers bulk selection here.
    assert!(!writable.contains("wf-sel"));
    let read_only = stuck(true).handle(req).await.body;
    assert!(read_only.contains("approve.1") && !read_only.contains("name=\"token\""));
}

/// Without `hx-disinherit`, buttons inside a self-refreshing block inherit its `hx-select` and
/// the action's response is filtered away.
#[tokio::test]
async fn refreshing_blocks_do_not_leak_their_htmx_attributes() {
    for path in ["/paused", "/runs/cccccccc-3"] {
        let body = panel().handle(get(path, "127.0.0.1")).await.body;
        assert!(body.contains("hx-disinherit=\"*\""), "{path}");
    }
}

/// A source that can queue jobs and keeps an audit log, for the recovery features.
#[derive(Default)]
struct Recovering {
    events: Log,
    audit: Arc<Mutex<Vec<AuditEntry>>>,
}

fn base() -> Fake {
    Fake(runs(), Log::default())
}

impl Source for Recovering {
    fn runs(&self, q: RunQuery) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        Box::pin(async move { base().runs(q).await })
    }
    fn run(&self, id: &str) -> BoxFuture<'_, SourceResult<Option<RunDetail>>> {
        let id = id.to_owned();
        Box::pin(async move { base().run(&id).await })
    }
    fn overdue(&self) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        Box::pin(async { Ok(vec![row("dddddddd-4", "drip", "running")]) })
    }
    fn lease_lost(&self, ids: Vec<String>) -> BoxFuture<'_, SourceResult<Vec<String>>> {
        Box::pin(async move { Ok(ids.into_iter().filter(|id| id == "dddddddd-4").collect()) })
    }
    fn cancel(&self, _: &str, _: &str) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async { Ok(true) })
    }
    fn retry(&self, id: &str) -> BoxFuture<'_, SourceResult<bool>> {
        self.events.lock().unwrap().push(format!("retry {id}"));
        Box::pin(async { Ok(true) })
    }
    fn resume(&self, _: &str, _: &str) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async { Ok(true) })
    }
    fn requeue(&self, id: &str) -> BoxFuture<'_, SourceResult<bool>> {
        self.events.lock().unwrap().push(format!("requeue {id}"));
        Box::pin(async { Ok(true) })
    }
    fn audit(&self, entry: AuditEntry) -> BoxFuture<'_, SourceResult<()>> {
        self.audit.lock().unwrap().push(entry);
        Box::pin(async { Ok(()) })
    }
}

fn recovering(read_only: bool) -> (Panel, Log, Arc<Mutex<Vec<AuditEntry>>>) {
    let source = Recovering::default();
    let (events, audit) = (source.events.clone(), source.audit.clone());
    let store = MemorySettings::default();
    store
        .save(&Settings {
            read_only,
            ..Settings::default()
        })
        .unwrap();
    let panel = Panel::new(
        "/workflows",
        "workflow_runs",
        "workflow_steps",
        Arc::new(source),
        Box::new(store),
    );
    (panel, events, audit)
}

fn group_key(body: &str) -> String {
    let start = body.find("failures?group=").unwrap() + "failures?group=".len();
    body[start..start + 16].to_owned()
}

#[tokio::test]
async fn failures_are_grouped_and_a_group_is_retried_and_audited() {
    let (p, events, audit) = recovering(false);
    let list = p.handle(get("/failures", "127.0.0.1")).await.body;
    assert!(
        list.contains("charge") && list.contains("declined"),
        "{list}"
    );
    assert!(!list.contains("Retry group"));
    let key = group_key(&list);

    let mut req = get("/failures", "127.0.0.1");
    req.query.insert("group".into(), key.clone());
    let one = p.handle(req).await.body;
    assert!(one.contains("Retry group") && one.contains("bbbbbbbb-2"));

    let path = format!("/failures/{key}/retry");
    let r = p.handle(act(&path, &[], true)).await;
    assert!(r.body.contains("retry: 1 done, 0 skipped"), "{}", r.body);
    assert_eq!(
        *events.lock().unwrap(),
        ["retry bbbbbbbb-2", "requeue bbbbbbbb-2"]
    );
    assert_eq!(
        *audit.lock().unwrap(),
        [AuditEntry {
            run_id: "bbbbbbbb-2".into(),
            action: "retry".into(),
            actor_ip: "127.0.0.1".into(),
            actor: None,
            detail: Some("step `charge` had failed after 3 tries: declined".into()),
        }]
    );
}

#[tokio::test]
async fn retry_says_it_was_queued_and_resume_audit_keeps_only_the_token() {
    let (p, _, audit) = recovering(false);
    let r = p.handle(act("/runs/bbbbbbbb-2/retry", &[], true)).await;
    assert!(r.body.contains("Queued for a worker now"), "{}", r.body);
    p.handle(act(
        "/runs/cccccccc-3/resume",
        &[("token", "approve"), ("value", "\"secret\"")],
        true,
    ))
    .await;
    let audit = audit.lock().unwrap();
    assert_eq!(audit[1].detail.as_deref(), Some("token `approve`"));
}

#[tokio::test]
async fn recover_and_group_retry_are_guarded() {
    let (p, events, _) = recovering(true);
    assert_eq!(p.handle(act("/recover", &[], true)).await.status, 403);
    assert_eq!(
        p.handle(act("/failures/abc/retry", &[], true)).await.status,
        403
    );
    assert!(
        !p.handle(get("/", "127.0.0.1"))
            .await
            .body
            .contains("Recover overdue")
    );
    let (p, events_writable, audit) = recovering(false);
    assert_eq!(p.handle(act("/recover", &[], false)).await.status, 403);
    assert!(events.lock().unwrap().is_empty() && events_writable.lock().unwrap().is_empty());

    let r = p.handle(act("/recover", &[], true)).await;
    assert!(
        r.body.contains("recover: 1 queued for a worker"),
        "{}",
        r.body
    );
    assert_eq!(*events_writable.lock().unwrap(), ["requeue dddddddd-4"]);
    assert_eq!(audit.lock().unwrap()[0].action, "recover");
}

#[tokio::test]
async fn a_lost_lease_is_labelled_and_a_missing_heartbeat_is_said() {
    let (p, ..) = recovering(false);
    let body = p.handle(get("/", "127.0.0.1")).await.body;
    assert!(body.contains("Lease lost") && body.contains("Recover overdue"));
    assert!(body.contains("No recover heartbeat has been recorded"));
}

#[tokio::test]
async fn metrics_page_renders_svg_charts_and_filters() {
    let p = panel();
    let mut req = get("/trends", "127.0.0.1");
    req.query.insert("window".into(), "24h".into());
    let r = p.handle(req).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(
        r.body.contains("Throughput")
            && r.body.contains("Failure rate")
            && r.body.contains("p95 duration"),
        "{}",
        r.body
    );
}

#[tokio::test]
async fn prometheus_endpoint_is_opt_in_and_ip_gated() {
    let p = panel();
    // Off by default -> 404.
    assert_eq!(p.handle(get("/metrics", "127.0.0.1")).await.status, 404);

    // Turn on via Settings -> 200 with Prometheus 0.0.4 text format.
    let mut req = post("allow 127.0.0.1", true, true, "127.0.0.1");
    req.form.insert("prometheus".into(), "1".into());
    let saved = p.handle(req).await;
    assert!(saved.body.contains("Saved."), "{}", saved.body);

    let prom = p.handle(get("/metrics", "127.0.0.1")).await;
    assert_eq!(prom.status, 200);
    assert!(prom.content_type.starts_with("text/plain; version=0.0.4"));
    assert!(
        prom.body
            .contains("workflow_lens_runs{status=\"completed\"} 1")
    );
    assert!(prom.body.contains("workflow_lens_overdue_runs 0"));
    assert!(
        prom.body
            .contains("workflow_lens_workflow_runs{workflow=\"order\"} 2")
    );

    // Still protected by IP rules.
    assert_eq!(p.handle(get("/metrics", "8.8.8.8")).await.status, 403);
}

#[tokio::test]
async fn alert_settings_save_and_validate_webhook_url() {
    let p = panel();
    let mut bad = post("allow 127.0.0.1", true, true, "127.0.0.1");
    bad.form.insert("alerts_enabled".into(), "1".into());
    bad.form.insert("slack_webhook".into(), "ftp://bad".into());
    let r = p.handle(bad).await;
    assert!(r.body.contains("https://"), "{}", r.body);

    let mut good = post("allow 127.0.0.1", true, true, "127.0.0.1");
    good.form.insert("alerts_enabled".into(), "1".into());
    good.form.insert(
        "slack_webhook".into(),
        "https://hooks.slack.com/services/T/B/X".into(),
    );
    good.form.insert("mail_to".into(), "ops@example.com".into());
    good.form.insert("failure_rate_percent".into(), "15".into());
    good.form.insert("cooldown_minutes".into(), "45".into());
    let r = p.handle(good).await;
    assert!(r.body.contains("Saved."), "{}", r.body);
    let s = p.settings();
    assert!(s.alerts.enabled);
    assert_eq!(s.alerts.failure_rate_percent, 15);
    assert_eq!(s.alerts.cooldown_minutes, 45);
    assert_eq!(s.alerts.mail_to, "ops@example.com");
}

#[tokio::test]
async fn read_only_settings_store_refuses_all_mutations() {
    let locked = Settings {
        enabled: true,
        read_only: true,
        prometheus: true,
        alerts: AlertSettings::default(),
        rules: Vec::new(),
        ..Settings::default()
    };
    let p = Panel::new(
        "/workflows",
        "workflow_runs",
        "workflow_steps",
        Arc::new(Fake(runs(), Log::default())),
        Box::new(ReadOnlySettings(locked.clone())),
    );
    let mut attempt = post("allow 203.0.113.5", false, true, "203.0.113.5");
    attempt.form.insert("alerts_enabled".into(), "1".into());
    attempt
        .form
        .insert("slack_webhook".into(), "https://evil.example/hook".into());
    let resp = p.handle(attempt).await;
    assert!(resp.body.contains("settings are locked"), "{}", resp.body);
    assert_eq!(p.settings(), locked);
}

#[tokio::test]
async fn alert_settings_refuse_plain_http_webhooks_and_bad_recipients() {
    let p = panel();
    for (field, value, said) in [
        ("slack_webhook", "http://10.0.0.5/internal", "https://"),
        ("slack_webhook", "https://hooks.example/a b", "https://"),
        (
            "mail_to",
            "ops@example.com, not-an-address",
            "not-an-address",
        ),
        (
            "mail_to",
            "ops@example.com\r\nBcc: x@evil.test",
            "not an email",
        ),
    ] {
        let mut req = post("allow 127.0.0.1", true, true, "127.0.0.1");
        req.form.insert("alerts_enabled".into(), "1".into());
        req.form.insert(field.into(), value.into());
        let r = p.handle(req).await;
        assert!(!r.body.contains("Saved."), "{field}={value:?} was saved");
        assert!(r.body.contains(said), "{field}={value:?}: {}", r.body);
    }
    assert!(!p.settings().alerts.enabled);
}

#[tokio::test]
async fn archived_run_page_renders_its_summary() {
    let r = panel().handle(get("/runs/pruned-1", "127.0.0.1")).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("Recorded steps"), "{}", r.body);
    assert!(!r.body.contains(">Retry<"), "archived runs have no actions");
    assert_eq!(
        panel().handle(get("/runs/nope", "127.0.0.1")).await.status,
        404
    );
}

#[tokio::test]
async fn a_viewer_can_look_but_not_touch_or_open_settings() {
    let (p, log) = writable();
    let viewer = |mut req: Req| {
        req.actor = Actor::viewer("v@example.com");
        req
    };
    let page = p.handle(viewer(get("/runs/bbbbbbbb-2", "127.0.0.1"))).await;
    assert_eq!(page.status, 200);
    assert!(page.body.contains("<body class=\"viewer\">") && !page.body.contains(">Retry<"));
    assert_eq!(
        p.handle(viewer(get("/settings", "127.0.0.1"))).await.status,
        403
    );
    for path in [
        "/runs/bbbbbbbb-2/retry",
        "/runs/bulk",
        "/recover",
        "/failures/x/retry",
        "/settings",
    ] {
        assert_eq!(
            p.handle(viewer(act(path, &[], true))).await.status,
            403,
            "{path}"
        );
    }
    assert!(log.lock().unwrap().is_empty());
    // The same panel still lets an operator act.
    assert_eq!(
        p.handle(act("/runs/bbbbbbbb-2/retry", &[], true))
            .await
            .status,
        200
    );
}

#[tokio::test]
async fn the_audit_entry_names_the_operator() {
    let (p, _, audit) = recovering(false);
    let mut req = act("/runs/bbbbbbbb-2/retry", &[], true);
    req.actor = Actor::operator("ops@example.com");
    p.handle(req).await;
    assert_eq!(
        audit.lock().unwrap()[0].actor.as_deref(),
        Some("ops@example.com")
    );
}

#[tokio::test]
async fn ip_rules_can_be_left_to_the_gate() {
    let strict = panel();
    assert_eq!(strict.handle(get("/", "8.8.8.8")).await.status, 403);
    let gated = panel().without_ip_rules();
    assert_eq!(gated.handle(get("/", "8.8.8.8")).await.status, 200);
}

/// One overdue run on a queue nobody serves.
struct NoWorker;

impl Source for NoWorker {
    fn runs(&self, _: RunQuery) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        Box::pin(async { Ok(vec![]) })
    }
    fn run(&self, _: &str) -> BoxFuture<'_, SourceResult<Option<RunDetail>>> {
        Box::pin(async { Ok(None) })
    }
    fn overdue(&self) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        Box::pin(async { Ok(vec![row("late-run-1", "drip", "waiting")]) })
    }
    fn cancel(&self, _: &str, _: &str) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async { Ok(false) })
    }
    fn retry(&self, _: &str) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async { Ok(false) })
    }
    fn resume(&self, _: &str, _: &str) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async { Ok(false) })
    }
    fn queues(&self) -> BoxFuture<'_, SourceResult<Vec<QueueFacts>>> {
        Box::pin(async {
            Ok(vec![QueueFacts {
                connection: "database".into(),
                queue: "emails".into(),
                workers: Some(vec![]),
                ..QueueFacts::default()
            }])
        })
    }
}

#[tokio::test]
async fn the_queues_page_and_the_overdue_banner_say_why_runs_are_stuck() {
    let p = Panel::new(
        "/workflows",
        "workflow_runs",
        "workflow_steps",
        Arc::new(NoWorker),
        Box::new(MemorySettings::default()),
    );
    let page = p.handle(get("/queues", "127.0.0.1")).await;
    assert_eq!(page.status, 200, "{}", page.body);
    assert!(page.body.contains("No worker") && page.body.contains("emails"));
    let banner = p.handle(get("/", "127.0.0.1")).await.body;
    assert!(
        banner.contains("No worker is serving `emails`."),
        "{banner}"
    );
    // No queue facts: the general advice stays.
    let general = stuck(true).handle(get("/", "127.0.0.1")).await.body;
    assert!(general.contains("Check that a queue worker is running"));
}

/// A run with a secret in its input and in a step result.
struct Secretive;

impl Source for Secretive {
    fn runs(&self, q: RunQuery) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        Box::pin(async move { base().runs(q).await })
    }
    fn run(&self, id: &str) -> BoxFuture<'_, SourceResult<Option<RunDetail>>> {
        let id = id.to_owned();
        Box::pin(async move {
            Ok(base().run(&id).await?.map(|(run, mut steps)| {
                steps[0].error = None;
                steps[0].output = Some(r#"{"token":"hunter3"}"#.into());
                (run, steps)
            }))
        })
    }
    fn overdue(&self) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        Box::pin(async { Ok(vec![]) })
    }
    fn cancel(&self, _: &str, _: &str) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async { Ok(false) })
    }
    fn retry(&self, _: &str) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async { Ok(false) })
    }
    fn resume(&self, _: &str, _: &str) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async { Ok(false) })
    }
    fn payload(&self, _: &str) -> BoxFuture<'_, SourceResult<Option<Payload>>> {
        Box::pin(async {
            Ok(Some(Payload {
                input: Some(
                    r#"{"email":"a@b.c","password":"hunter2","phone":"555-0100","x":"<script>"}"#
                        .into(),
                ),
                ..Payload::default()
            }))
        })
    }
}

fn secretive(show_payloads: bool) -> Panel {
    let store = MemorySettings::default();
    store
        .save(&Settings {
            show_payloads,
            mask: vec!["Phone".into()],
            ..Settings::default()
        })
        .unwrap();
    Panel::new(
        "/workflows",
        "workflow_runs",
        "workflow_steps",
        Arc::new(Secretive),
        Box::new(store),
    )
}

#[tokio::test]
async fn payloads_are_opt_in_masked_escaped_and_for_operators_only() {
    let path = "/runs/bbbbbbbb-2";
    let off = secretive(false).handle(get(path, "127.0.0.1")).await.body;
    assert!(
        !off.contains("Payloads") && !off.contains("a@b.c") && !off.contains("hunter"),
        "{off}"
    );

    let on = secretive(true).handle(get(path, "127.0.0.1")).await.body;
    assert!(on.contains("Payloads") && on.contains("a@b.c"), "{on}");
    for secret in ["hunter2", "hunter3", "555-0100", "<script>\""] {
        assert!(!on.contains(secret), "{secret}");
    }

    let mut viewer = get(path, "127.0.0.1");
    viewer.actor = Actor::viewer("v@example.com");
    let seen = secretive(true).handle(viewer).await.body;
    assert!(
        !seen.contains("a@b.c") && !seen.contains("Payloads"),
        "{seen}"
    );
}

fn search(text: &str) -> Req {
    let mut req = get("/runs", "127.0.0.1");
    req.query.insert("search".into(), text.into());
    req
}

#[tokio::test]
async fn the_search_box_understands_terms_and_explains_mistakes() {
    let p = panel();
    let body = p.handle(search("status:failed")).await.body;
    assert!(
        body.contains("bbbbbbbb-2") && !body.contains("aaaaaaaa-1"),
        "{body}"
    );
    let body = p.handle(search("workflow:*mai*")).await.body;
    assert!(
        body.contains("cccccccc-3") && !body.contains("aaaaaaaa-1"),
        "{body}"
    );
    let bad = p.handle(search("status:done")).await;
    assert_eq!(bad.status, 400);
    assert!(bad.body.contains("is not a status"));
}

#[tokio::test]
async fn views_are_saved_listed_replaced_deleted_and_survive_a_settings_save() {
    let (p, _) = writable();
    let save =
        |name: &str, search: &str| act("/views", &[("name", name), ("search", search)], true);
    assert_eq!(
        p.handle(act("/views", &[("name", "x")], false))
            .await
            .status,
        403
    );
    assert_eq!(p.handle(save("", "a")).await.status, 400);
    assert_eq!(p.handle(save("bad", "status:nope")).await.status, 400);
    let page = p
        .handle(save("Failed <orders>", "status:failed"))
        .await
        .body;
    assert!(page.contains("Saved view Failed &lt;orders&gt;."), "{page}");
    assert!(page.contains("search=status%3Afailed"));
    p.handle(save("Failed <orders>", "status:failed workflow:order*"))
        .await;
    assert_eq!(p.settings().views.len(), 1);
    p.handle(post("allow 127.0.0.1", true, true, "127.0.0.1"))
        .await;
    assert_eq!(
        p.settings().views.len(),
        1,
        "saving settings must keep views"
    );
    p.handle(act("/views/delete", &[("name", "Failed <orders>")], true))
        .await;
    assert!(p.settings().views.is_empty());

    // Read-only mode still allows views; a viewer can't touch them.
    assert_eq!(panel().handle(save("mine", "")).await.status, 200);
    let mut viewer = save("theirs", "");
    viewer.actor = Actor::viewer("v@example.com");
    assert_eq!(p.handle(viewer).await.status, 403);
    let mut page = get("/runs", "127.0.0.1");
    page.actor = Actor::viewer("v@example.com");
    assert!(!p.handle(page).await.body.contains("Save view"));
}

#[tokio::test]
async fn a_trace_link_appears_once_a_safe_template_is_saved() {
    let (p, _) = writable();
    let run = || get("/runs/aaaaaaaa-1", "127.0.0.1");
    assert!(!p.handle(run()).await.body.contains("Open trace"));
    let save = |url: &str| {
        let mut req = post("allow 127.0.0.1", true, true, "127.0.0.1");
        req.form.insert("trace_url".into(), url.into());
        req
    };
    let refused = p.handle(save("javascript:alert(1)")).await.body;
    assert!(refused.contains("must start with http"), "{refused}");
    assert!(p.settings().trace_url.is_empty());
    p.handle(save("https://t.example/?id={run_id}&q=\"<x>"))
        .await;
    let body = p.handle(run()).await.body;
    assert!(body.contains("Open trace") && body.contains("rel=\"noopener noreferrer\""));
    assert!(
        body.contains("id=aaaaaaaa-1") && !body.contains("\"<x>"),
        "{body}"
    );
    // A save that doesn't carry the field keeps it.
    p.handle(post("allow 127.0.0.1", true, true, "127.0.0.1"))
        .await;
    assert!(!p.settings().trace_url.is_empty());
    // Read-only mode still offers the link.
    let locked = panel();
    locked.handle(save("https://t.example/{run_id}")).await;
    assert!(locked.handle(run()).await.body.contains("Open trace"));
}

/// Runs that ended on known versions.
struct Versioned;

impl Source for Versioned {
    fn runs(&self, q: RunQuery) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        Box::pin(async move { base().runs(q).await })
    }
    fn run(&self, id: &str) -> BoxFuture<'_, SourceResult<Option<RunDetail>>> {
        let id = id.to_owned();
        Box::pin(async move { base().run(&id).await })
    }
    fn overdue(&self) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        Box::pin(async { Ok(vec![]) })
    }
    fn cancel(&self, _: &str, _: &str) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async { Ok(false) })
    }
    fn retry(&self, _: &str) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async { Ok(false) })
    }
    fn resume(&self, _: &str, _: &str) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async { Ok(false) })
    }
    fn versions(&self, ids: Vec<String>) -> BoxFuture<'_, SourceResult<BTreeMap<String, String>>> {
        Box::pin(async move { Ok(ids.into_iter().map(|id| (id, "a1b2<c>".into())).collect()) })
    }
}

#[tokio::test]
async fn failures_and_run_pages_show_the_version_escaped() {
    let p = Panel::new(
        "/workflows",
        "workflow_runs",
        "workflow_steps",
        Arc::new(Versioned),
        Box::new(MemorySettings::default()),
    );
    let failures = p.handle(get("/failures", "127.0.0.1")).await.body;
    assert!(failures.contains("a1b2&lt;c&gt;\u{a0}×1"), "{failures}");
    let run = p.handle(get("/runs/bbbbbbbb-2", "127.0.0.1")).await.body;
    assert!(
        run.contains("Ended on version") && run.contains("a1b2&lt;c&gt;"),
        "{run}"
    );
    let plain = panel()
        .handle(get("/runs/bbbbbbbb-2", "127.0.0.1"))
        .await
        .body;
    assert!(!plain.contains("Ended on version"));
}

/// The fake runs plus a recorded bulk queue.
#[derive(Default)]
struct Bulky(Arc<Mutex<Vec<BulkRequest>>>);

impl Source for Bulky {
    fn runs(&self, q: RunQuery) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        Box::pin(async move { base().runs(q).await })
    }
    fn run(&self, id: &str) -> BoxFuture<'_, SourceResult<Option<RunDetail>>> {
        let id = id.to_owned();
        Box::pin(async move { base().run(&id).await })
    }
    fn overdue(&self) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        Box::pin(async { Ok(vec![]) })
    }
    fn cancel(&self, _: &str, _: &str) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async { Ok(false) })
    }
    fn retry(&self, _: &str) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async { Ok(false) })
    }
    fn resume(&self, _: &str, _: &str) -> BoxFuture<'_, SourceResult<bool>> {
        Box::pin(async { Ok(false) })
    }
    fn bulk_start(&self, request: BulkRequest) -> BoxFuture<'_, SourceResult<Option<String>>> {
        self.0.lock().unwrap().push(request);
        Box::pin(async { Ok(Some("b1".into())) })
    }
    fn bulk_progress(&self, id: &str) -> BoxFuture<'_, SourceResult<Option<BulkProgress>>> {
        let found = (id == "b1").then(|| BulkProgress {
            title: "retry 1 runs".into(),
            percent: 40,
            failed_jobs: 0,
            finished: false,
            cancelled: false,
        });
        Box::pin(async move { Ok(found) })
    }
}

fn bulky(read_only: bool) -> (Panel, Arc<Mutex<Vec<BulkRequest>>>) {
    let source = Bulky::default();
    let log = source.0.clone();
    let store = MemorySettings::default();
    store
        .save(&Settings {
            read_only,
            ..Settings::default()
        })
        .unwrap();
    let panel = Panel::new(
        "/workflows",
        "workflow_runs",
        "workflow_steps",
        Arc::new(source),
        Box::new(store),
    );
    (panel, log)
}

#[tokio::test]
async fn all_matching_shows_the_count_first_and_starts_only_what_was_agreed() {
    let (p, log) = bulky(false);
    let form = [("action", "retry"), ("workflow", "order")];
    let preview = p.handle(act("/matching", &form, true)).await.body;
    assert!(preview.contains("<b>1</b> failed run matches"), "{preview}");
    assert!(log.lock().unwrap().is_empty(), "a preview changes nothing");

    // Fewer agreed than match now: nothing starts.
    let mut start = form.to_vec();
    start.push(("expected", "0"));
    let body = p.handle(act("/matching/start", &start, true)).await.body;
    assert!(body.contains("confirm again") && log.lock().unwrap().is_empty());

    start[2] = ("expected", "1");
    let body = p.handle(act("/matching/start", &start, true)).await.body;
    assert!(body.contains("Started.") && body.contains("40%"), "{body}");
    let started = log.lock().unwrap().clone();
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].action, "retry");
    assert_eq!(started[0].ids, ["bbbbbbbb-2"]);

    // Cancel selects only unfinished runs.
    let form = [("action", "cancel"), ("search", "workflow:*")];
    let cancel = p.handle(act("/matching", &form, true)).await.body;
    assert!(
        cancel.contains("<b>1</b> unfinished run matches"),
        "{cancel}"
    );
}

#[tokio::test]
async fn all_matching_needs_a_filter_and_is_guarded() {
    let (p, log) = bulky(false);
    for form in [
        vec![("action", "cancel")],
        vec![("action", "cancel"), ("status", "waiting")],
    ] {
        let r = p.handle(act("/matching", &form, true)).await;
        assert_eq!(r.status, 400, "{}", r.body);
    }
    let form = [
        ("action", "retry"),
        ("workflow", "order"),
        ("expected", "9"),
    ];
    assert_eq!(
        p.handle(act("/matching/start", &form, false)).await.status,
        403
    );
    let (locked, locked_log) = bulky(true);
    assert_eq!(
        locked
            .handle(act("/matching/start", &form, true))
            .await
            .status,
        403
    );
    assert_eq!(
        locked
            .handle(act("/bulk/b1/cancel", &[], true))
            .await
            .status,
        403
    );
    let mut viewer = act("/matching/start", &form, true);
    viewer.actor = Actor::viewer("v");
    assert_eq!(p.handle(viewer).await.status, 403);
    assert!(log.lock().unwrap().is_empty() && locked_log.lock().unwrap().is_empty());
    assert_eq!(p.handle(get("/bulk/other", "127.0.0.1")).await.status, 404);
}

#[tokio::test]
async fn the_run_page_draws_a_flow_chart_with_escaped_names() {
    let body = secretive(false)
        .handle(get("/runs/bbbbbbbb-2", "127.0.0.1"))
        .await
        .body;
    assert!(
        body.contains("<h2>Flow</h2>") && body.contains("class=\"node k-step s-failed"),
        "{body}"
    );
    let live = panel()
        .handle(get("/runs/cccccccc-3/live", "127.0.0.1"))
        .await
        .body;
    // Inside `#run`, so the live refresh redraws it.
    assert!(live.find("id=\"run\"") < live.find("<h2>Flow</h2>"));
    assert!(live.contains("Not finished"));
}

#[tokio::test]
async fn alert_channels_and_workflow_rules_are_checked_before_saving() {
    let (p, _) = writable();
    let save = |fields: &[(&str, &str)]| {
        let mut req = post("allow 127.0.0.1", true, true, "127.0.0.1");
        for (k, v) in fields {
            req.form.insert((*k).into(), (*v).into());
        }
        req
    };
    for (field, value, why) in [
        ("webhook_url", "http://internal/", "https://"),
        ("pagerduty_key", "short", "32 letters"),
        ("workflow_rules", "order p95=soon", "line 1"),
    ] {
        let body = p.handle(save(&[(field, value)])).await.body;
        assert!(body.contains(why), "{field}: {body}");
    }
    assert_eq!(p.settings().alerts, AlertSettings::default());
    let key = "0123456789abcdef0123456789abcdef";
    p.handle(save(&[
        ("webhook_url", "https://hooks.example/x"),
        ("pagerduty_key", key),
        ("workflow_rules", "order.* failure_rate=5"),
    ]))
    .await;
    assert_eq!(p.settings().alerts.pagerduty_key, key);
    // A save without these fields keeps them.
    p.handle(save(&[("failure_rate_percent", "20")])).await;
    assert_eq!(p.settings().alerts.webhook_url, "https://hooks.example/x");
    assert_eq!(p.settings().alerts.workflow_rules, "order.* failure_rate=5");
    // Secrets are masked inputs.
    let page = p.handle(get("/settings", "127.0.0.1")).await.body;
    assert!(page.contains("type=\"password\" autocomplete=\"off\" name=\"pagerduty_key\""));
}

#[tokio::test]
async fn export_follows_the_filter_and_is_not_for_viewers() {
    let p = panel();
    let mut req = get("/export/runs.csv", "127.0.0.1");
    req.query.insert("search".into(), "status:failed".into());
    let csv = p.handle(req).await;
    assert_eq!(
        (csv.status, csv.content_type),
        (200, "text/csv; charset=utf-8")
    );
    assert!(
        csv.body.contains("bbbbbbbb-2") && !csv.body.contains("aaaaaaaa-1"),
        "{}",
        csv.body
    );
    let json = p.handle(get("/export/runs.json", "127.0.0.1")).await;
    assert_eq!(json.content_type, "application/json");
    assert!(json.body.contains("\"truncated\":false") && json.body.contains("aaaaaaaa-1"));
    assert_eq!(
        p.handle(get("/export/other.xml", "127.0.0.1")).await.status,
        404
    );
    assert_eq!(
        p.handle(get("/export/runs.csv", "8.8.8.8")).await.status,
        403
    );
    for path in ["/export/runs.csv", "/settings/expired"] {
        let mut viewer = get(path, "127.0.0.1");
        viewer.actor = Actor::viewer("v");
        assert_eq!(p.handle(viewer).await.status, 403, "{path}");
    }
}

#[tokio::test]
async fn retention_is_off_by_default_and_refuses_short_periods() {
    let (p, _) = writable();
    assert_eq!(p.settings().history_retention_days, 0);
    let save = |days: &str| {
        let mut req = post("allow 127.0.0.1", true, true, "127.0.0.1");
        req.form
            .insert("history_retention_days".into(), days.into());
        req
    };
    for bad in ["1", "6", "3651", "-5", "x"] {
        assert!(
            p.handle(save(bad)).await.body.contains("7 to 3650"),
            "{bad}"
        );
        assert_eq!(p.settings().history_retention_days, 0);
    }
    p.handle(save("30")).await;
    assert_eq!(p.settings().history_retention_days, 30);
    p.handle(post("allow 127.0.0.1", true, true, "127.0.0.1"))
        .await;
    assert_eq!(
        p.settings().history_retention_days,
        30,
        "an absent field keeps it"
    );
    let note = p.handle(get("/settings/expired", "127.0.0.1")).await.body;
    assert!(note.contains("no history table"), "{note}");
    p.handle(save("0")).await;
    assert_eq!(p.settings().history_retention_days, 0);
}

/// Inside the settings form, an htmx element inherits `hx-target="body"` unless it says otherwise,
/// and its answer would replace the whole page.
#[tokio::test]
async fn the_retention_note_loads_into_itself() {
    let body = panel().handle(get("/settings", "127.0.0.1")).await.body;
    assert!(
        body.contains("/settings/expired\" hx-trigger=\"load\" hx-target=\"this\""),
        "{body}"
    );
}

#[tokio::test]
async fn pages_mark_their_times_and_serve_the_preferences_script() {
    let p = panel();
    let runs = p.handle(get("/runs", "127.0.0.1")).await.body;
    assert!(runs.contains("/workflows/assets/lens.js"));
    assert!(
        runs.contains("<time datetime=\"2026-12-02T03:00:00Z\">2026-12-02 03:00:00</time>"),
        "{runs}"
    );
    assert!(runs.contains("data-pref=\"theme\"") && runs.contains("data-pref=\"zone\""));
    // The date filters are applied in UTC whatever the display shows.
    assert!(runs.contains("From (UTC)"));
    let script = p.handle(get("/assets/lens.js", "127.0.0.1")).await;
    assert_eq!(script.status, 200);
    assert_eq!(script.content_type, "text/javascript; charset=utf-8");
    assert!(script.body.contains("lens-theme"));
}
