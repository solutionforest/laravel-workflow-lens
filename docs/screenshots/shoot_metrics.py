"""Metrics & Prometheus screenshot from the example app. Run from examples/app with a fresh
database after `serve --port=8123` and read-only off."""
import os
import sqlite3
import subprocess
import time
import urllib.request
from datetime import datetime, timedelta, timezone

from playwright.sync_api import sync_playwright

HOST = os.environ.get("LENS_HOST", "http://127.0.0.1:8123")
BASE = HOST + "/workflows"
APP = "./target/debug/workflow-lens-example-app"
OUT = "../../docs/screenshots"


def work():
    subprocess.run([APP, "queue:work", "--stop-when-empty"], check=True, capture_output=True)


urllib.request.urlopen(HOST + "/start").read()
work()
time.sleep(2)
work()

# Seed 12 five-minute snapshot buckets over the last hour so the trend charts show realistic curves.
now = datetime.now(timezone.utc).replace(second=0, microsecond=0)
now = now - timedelta(minutes=now.minute % 5)
db = sqlite3.connect("database.sqlite")
series = [
    (11, 14, 13, 1, 0, 1450),
    (10, 18, 17, 1, 0, 1620),
    (9, 22, 20, 2, 0, 1890),
    (8, 19, 18, 1, 0, 1510),
    (7, 25, 24, 1, 0, 1420),
    (6, 30, 24, 5, 1, 2850),
    (5, 28, 20, 8, 0, 3420),
    (4, 24, 21, 3, 0, 2100),
    (3, 21, 20, 1, 0, 1580),
    (2, 26, 25, 1, 0, 1390),
    (1, 29, 28, 1, 0, 1310),
    (0, 23, 22, 1, 0, 1280),
]
for offset, total, ok, fail, cancel, p95 in series:
    bucket = (now - timedelta(minutes=offset * 5)).strftime("%Y-%m-%dT%H:%M:%SZ")
    for wf, scale in [("*", 1.0), ("user.onboard", 0.6), ("order.fulfil", 0.4)]:
        t = max(1, int(round(total * scale)))
        f = int(round(fail * scale))
        c = int(round(cancel * scale))
        comp = max(0, t - f - c)
        db.execute(
            "INSERT OR REPLACE INTO workflow_lens_metrics "
            "(bucket, workflow, total, completed, failed, cancelled, p95_ms) "
            "VALUES (?, ?, ?, ?, ?, ?, ?)",
            (bucket, wf, t, comp, f, c, p95),
        )
db.commit()
db.close()

with sync_playwright() as p:
    browser = p.chromium.launch()
    page = browser.new_page(viewport={"width": 1180, "height": 760})
    errors = []
    page.on(
        "response",
        lambda r: errors.append(f"{r.status} {r.url}")
        if r.status >= 400 and "favicon" not in r.url
        else None,
    )
    try:
        # Enable Prometheus via Settings so the Metrics page link and /metrics endpoint can be verified.
        page.goto(f"{BASE}/settings")
        page.check("input[name=prometheus]")
        page.click("button:has-text('Save changes')")
        page.wait_for_selector("text=Saved.")

        prom = urllib.request.urlopen(f"{BASE}/metrics").read().decode()
        assert "workflow_lens_runs{" in prom, "Prometheus output missing workflow_lens_runs"
        assert "workflow_lens_overdue_runs" in prom

        page.goto(f"{BASE}/trends?window=1h")
        page.wait_for_selector("svg.chart-svg")
        page.screenshot(path=f"{OUT}/22-metrics-trends.png", full_page=True)
        print("errors:", errors)
    finally:
        browser.close()
