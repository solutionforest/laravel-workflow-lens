"""Export links and retention setting. Run from examples/app with a fresh database after
`serve --port=8123`."""
import sqlite3
import subprocess
import urllib.request

from playwright.sync_api import sync_playwright

HOST = "http://127.0.0.1:8123"
BASE = HOST + "/workflows"
APP = "./target/debug/workflow-lens-example-app"
OUT = "../../docs/screenshots"

def sql(query):
    db = sqlite3.connect("database.sqlite", timeout=10)
    rows = db.execute(query).fetchall()
    db.commit()
    db.close()
    return rows

urllib.request.urlopen(HOST + "/start").read()
subprocess.run([APP, "queue:work", "--stop-when-empty"], check=True, capture_output=True)

with sync_playwright() as p:
    browser = p.chromium.launch()
    page = browser.new_page(viewport={"width": 1180, "height": 760}, accept_downloads=True)
    errors = []
    page.on("response", lambda r: errors.append(f"{r.status} {r.url}") if r.status >= 400 and "favicon" not in r.url else None)
    page.goto(BASE + "/runs?status=failed")
    with page.expect_download() as info:
        page.click("a:has-text('CSV')")
    download = info.value
    assert download.suggested_filename == "runs.csv"
    text = open(download.path()).read()
    assert text.startswith("id,workflow,") and "failed" in text and "completed" not in text, text[:400]

    total = sql("select count(*) from workflow_lens_history")[0][0]
    assert total >= 3, total
    sql("update workflow_lens_history set finished_at='2026-01-01T00:00:00+00:00' where workflow='order.fulfil'")
    old = sql("select count(*) from workflow_lens_history where workflow='order.fulfil'")[0][0]
    runs = sql("select count(*) from workflow_runs")[0][0]

    urllib.request.urlopen(HOST + "/prune-now").read()  # retention off: nothing goes
    assert sql("select count(*) from workflow_lens_history")[0][0] == total

    page.goto(BASE + "/settings")
    page.fill("input[name=history_retention_days]", "30")
    page.click("button:has-text('Save changes')")
    page.wait_for_selector(f"text={old} summaries are older than 30 days")
    page.locator("input[name=history_retention_days]").locator("xpath=..").screenshot(path=f"{OUT}/33-retention.png")
    urllib.request.urlopen(HOST + "/prune-now").read()
    assert sql("select count(*) from workflow_lens_history")[0][0] == total - old
    assert sql("select count(*) from workflow_runs")[0][0] == runs, "the framework's runs were touched"
    print("history", total, "->", total - old, "errors:", errors)
    browser.close()
