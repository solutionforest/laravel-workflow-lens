"""Failure and recovery screenshots from the example app. Run from examples/app with a fresh
database after `serve --port=8123` and read-only off. Takes over a minute (overdue grace period)."""
import os
import sqlite3
import subprocess
import time
import urllib.request

from playwright.sync_api import sync_playwright

HOST = os.environ.get("LENS_HOST", "http://127.0.0.1:8123")
BASE = HOST + "/workflows"
APP = "./target/debug/workflow-lens-example-app"
OUT = "../../docs/screenshots"

def artisan(*args):
    return subprocess.run([APP, *args], check=True, capture_output=True, text=True).stdout

def work():
    artisan("queue:work", "--stop-when-empty")

def query(sql, *args):
    db = sqlite3.connect("database.sqlite", timeout=10)
    rows = db.execute(sql, args).fetchall()
    db.commit()
    db.close()
    return rows

def status(run):
    return query("select status from workflow_runs where id=?", run)[0][0]

for flag in ["gateway-is-back", "mail-is-back"]:
    if os.path.exists(flag):
        os.remove(flag)
urllib.request.urlopen(HOST + "/start").read()
urllib.request.urlopen(HOST + "/start").read()
work()
time.sleep(2)
work()

with sync_playwright() as p:
    browser = p.chromium.launch()
    page = browser.new_page(viewport={"width": 1180, "height": 760})
    page.on("dialog", lambda d: d.accept())
    errors = []
    page.on("response", lambda r: errors.append(f"{r.status} {r.url}") if r.status >= 400 and "favicon" not in r.url else None)

    def shot(name):
        page.screenshot(path=f"{OUT}/{name}.png", full_page=True)

    try:
        page.goto(BASE + "/failures")
        page.click("a.table-link:has-text('order.fulfil')")
        page.wait_for_selector("#group")
        shot("18-failures")
        failed = [r[0] for r in query("select id from workflow_runs where workflow='order.fulfil' and status='failed'")]
        assert len(failed) == 2

        # Group retry: a worker alone finishes the runs, with no workflow:recover.
        open("gateway-is-back", "w").close()
        page.click("button:has-text('Retry group')")
        page.wait_for_selector("text=retry: 2 done, 0 skipped")
        assert "wait for workflow:recover" not in page.inner_text("main")
        work()
        assert [status(r) for r in failed] == ["completed"] * 2, "requeued runs did not complete"
        page.goto(f"{BASE}/runs/{failed[0]}")
        assert "had failed after 1 try" in page.inner_text("main")
        shot("19-recovery-log")

        # A worker that died mid-step: running, with a lease in the past.
        dead = query("select id from workflow_runs where workflow='email.drip' limit 1")[0][0]
        query("update workflow_runs set status='running', leased_until=created_at, wake_at=null where id=?", dead)
        time.sleep(2)
        page.goto(f"{BASE}/runs/{dead}")
        page.wait_for_selector("text=Lease lost.")
        shot("20-lease-lost")

        # Runs nobody processed become overdue; the button queues them.
        urllib.request.urlopen(HOST + "/start").read()
        query("delete from jobs")  # their wake-up jobs are lost
        time.sleep(65)
        page.goto(BASE)
        page.wait_for_selector("[role=alert]")
        assert "No recover heartbeat" in page.inner_text("[role=alert]")
        shot("21-recover-overdue")
        page.click("button:has-text('Recover overdue')")
        page.wait_for_selector("text=queued for a worker")
        print(page.locator(".notice").first.inner_text())
        work()
        time.sleep(3)
        work()
        page.goto(BASE)
        assert page.locator("[role=alert]").count() == 0, page.locator("[role=alert]").all_inner_texts()

        # The scheduled recover reports its heartbeat.
        artisan("schedule:run")
        time.sleep(2)
        beats = query("select count(*) from workflow_lens_audit where action='heartbeat'")[0][0]
        print("heartbeats:", beats)
        assert beats == 1
        print("errors:", errors)
    finally:
        browser.close()
        if os.path.exists("gateway-is-back"):
            os.remove("gateway-is-back")
