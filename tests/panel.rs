use std::collections::BTreeMap;
use std::sync::Arc;
use workflow_horizon::source::{BoxFuture, SourceResult};
use workflow_horizon::*;

struct Fake(Vec<RunRow>);

fn row(id: &str, wf: &str, status: &str) -> RunRow {
    RunRow {
        id: id.into(),
        workflow: wf.into(),
        status: status.into(),
        error: (status == "failed").then(|| "boom <b>".into()),
        wake_at: None,
        created_at: "2026-12-02T03:00:00Z".into(),
        finished_at: None,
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
    fn run(&self, id: &str) -> BoxFuture<'_, SourceResult<Option<(RunRow, Vec<StepRow>)>>> {
        let found = self.0.iter().find(|r| r.id == id).cloned().map(|r| {
            (
                r,
                vec![StepRow {
                    kind: "step".into(),
                    name: "charge".into(),
                    status: "failed".into(),
                    tries: 3,
                    output: None,
                    error: Some("declined".into()),
                    wake_at: None,
                }],
            )
        });
        Box::pin(async move { Ok(found) })
    }
    fn overdue(&self) -> BoxFuture<'_, SourceResult<Vec<RunRow>>> {
        Box::pin(async { Ok(vec![]) })
    }
}

fn panel() -> Panel {
    let runs = vec![
        row("aaaaaaaa-1", "order", "completed"),
        row("bbbbbbbb-2", "order", "failed"),
        row("cccccccc-3", "email", "waiting"),
    ];
    Panel::new(
        "/workflows",
        "workflow_runs",
        Arc::new(Fake(runs)),
        Box::new(MemorySettings::default()),
    )
}

fn get(path: &str, ip: &str) -> Req {
    Req {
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
