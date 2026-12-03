"""Bulk-by-filter screenshots from the example app. Run from examples/app with a fresh database after
`serve --port=8123` and read-only off."""
import os
import sqlite3
import subprocess
import urllib.request

from playwright.sync_api import sync_playwright

HOST = "http://127.0.0.1:8123"
BASE = HOST + "/workflows"
APP = "./target/debug/workflow-lens-example-app"
OUT = "../../docs/screenshots"

def work():
    subprocess.run([APP, "queue:work", "--stop-when-empty"], check=True, capture_output=True)

def statuses():
    db = sqlite3.connect("database.sqlite", timeout=10)
    rows = db.execute("select status from workflow_runs where workflow='order.fulfil'").fetchall()
    db.close()
    return sorted(s for (s,) in rows)

if os.path.exists("gateway-is-back"):
    os.remove("gateway-is-back")
for _ in range(3):
    urllib.request.urlopen(HOST + "/start").read()
work()

with sync_playwright() as p:
    browser = p.chromium.launch()
    page = browser.new_page(viewport={"width": 1180, "height": 560})
    page.on("dialog", lambda d: d.accept())
    errors = []
    page.on("response", lambda r: errors.append(f"{r.status} {r.url}") if r.status >= 400 and "favicon" not in r.url else None)
    shot = lambda name: page.screenshot(path=f"{OUT}/{name}.png")
    try:
        page.goto(BASE + "/runs?status=failed&search=workflow%3Aorder.*")
        page.click("button:has-text('Retry all')")
        page.wait_for_selector("text=failed runs match")
        assert page.locator("header nav").count() == 1
        assert "3 failed runs match" in page.inner_text("main"), page.inner_text("main")
        shot("28-bulk-preview")
        assert statuses().count("failed") == 3, "a preview must change nothing"

        open("gateway-is-back", "w").close()
        page.click("button:has-text('Retry 3 runs')")
        page.wait_for_selector("text=Started.")
        assert "0%" in page.inner_text("#bulk")
        work()
        page.wait_for_selector("#bulk >> text=Finished", timeout=15000)
        assert "100%" in page.inner_text("#bulk")
        shot("29-bulk-finished")
        assert statuses().count("completed") == 6, statuses()

        # Stop: cancel all sleeping runs, then stop before a worker picks the batch up.
        page.goto(BASE + "/runs?workflow=email.drip")
        page.click("button:has-text('Cancel all')")
        page.click("button:has-text('Cancel 3 runs')")
        page.wait_for_selector("text=Started.")
        page.click("button:has-text('Stop')")
        page.wait_for_selector("#bulk >> text=Stopped")
        work()
        db = sqlite3.connect("database.sqlite")
        drips = [s for (s,) in db.execute("select status from workflow_runs where workflow='email.drip'")]
        db.close()
        assert drips == ["waiting"] * 3, drips
        print("errors:", errors)
    finally:
        browser.close()
        if os.path.exists("gateway-is-back"):
            os.remove("gateway-is-back")
