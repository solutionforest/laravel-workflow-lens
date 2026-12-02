"""Paused-board screenshots from the example app. Run from examples/app with a fresh database after
`serve --port=8123` and read-only off. Takes over two minutes: it waits past the overdue grace period."""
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

def work():
    subprocess.run([APP, "queue:work", "--stop-when-empty"], check=True, capture_output=True)

def start():
    urllib.request.urlopen(HOST + "/start").read()

start()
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

    def board(tab):
        page.goto(f"{BASE}/paused?tab={tab}")
        return page.inner_text("#board")

    assert "email.drip" in board("sleeping"); shot("13-paused-sleeping")
    assert "expense.7.approve" in board("waiting"); shot("14-paused-waiting")
    assert "SMTP timeout" in board("backoff"); shot("15-paused-backoff")
    assert page.locator("[role=alert]").count() == 0, "nothing should be overdue yet"

    # A typed value survives the 3-second refresh, then resumes the run. No worker runs after this,
    # so the resumed wait must show up as overdue.
    board("waiting")
    field = page.locator("input[aria-label='value for expense.7.approve']")
    field.fill("true")
    page.wait_for_timeout(4000)
    assert field.input_value() == "true", "refresh wiped the typed value"
    form = field.locator("xpath=..")
    resumed = form.get_attribute("hx-post").split("/runs/")[1].split("/")[0]
    form.locator("button").click()
    page.wait_for_selector("text=resume: done")
    assert page.locator("header nav").count() == 1, "the action response lost the page chrome"

    # Same check from a live run page, whose buttons sit inside the self-refreshing block.
    page.goto(f"{BASE}/runs?status=waiting&workflow=expense.approval")
    page.locator("tbody tr a").first.click()
    page.click("button:has-text('Cancel run')")
    page.wait_for_selector("text=cancel: done")
    assert page.locator("header nav").count() == 1, "cancel on a live run lost the page chrome"

    # A worker that died mid-step leaves a running run with an expired lease.
    db = sqlite3.connect("database.sqlite")
    dead = db.execute("select id from workflow_runs where workflow='email.drip'").fetchone()[0]
    db.execute("update workflow_runs set status='running', leased_until=created_at, wake_at=null where id=?", (dead,))
    db.commit()
    db.close()

    start()  # and nothing processes these
    time.sleep(70)
    page.goto(BASE); page.wait_for_selector("[role=alert]"); shot("16-overdue-banner")
    page.click("[role=alert] a")
    late = page.inner_text("#overdue")
    assert resumed[-8:] in late, "resumed but not advanced is missing"
    assert dead[-8:] in late, "expired lease is missing"
    shot("17-paused-overdue")
    print(page.inner_text("[role=alert]").replace("\n", " | "))

    work()
    time.sleep(3)
    work()
    page.goto(BASE)
    remaining = page.locator("[role=alert]").all_inner_texts()
    print("after a worker ran:", remaining)
    print("errors:", errors)
    browser.close()
