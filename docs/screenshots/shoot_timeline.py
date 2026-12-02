"""Run-timeline screenshots from the example app. Run from examples/app with a fresh database after
`serve --port=8123` and read-only off. Starts the runs and drives the queue worker itself."""
import os
import subprocess
import time
import urllib.request

from playwright.sync_api import sync_playwright

HOST = os.environ.get("LENS_HOST", "http://127.0.0.1:8123")
BASE = HOST + "/workflows"
APP = "./target/debug/workflow-lens-example-app"
OUT = "../../docs/screenshots"

def artisan(*args):
    subprocess.run([APP, *args], check=True, capture_output=True)

def work():
    artisan("queue:work", "--stop-when-empty")

if os.path.exists("mail-is-back"):
    os.remove("mail-is-back")
urllib.request.urlopen(HOST + "/start").read()
work()
time.sleep(2)  # the reference run's one-second nap
work()

with sync_playwright() as p:
    browser = p.chromium.launch()
    page = browser.new_page(viewport={"width": 1180, "height": 760})
    page.on("dialog", lambda d: d.accept())
    errors = []
    page.on("response", lambda r: errors.append(f"{r.status} {r.url}") if r.status >= 400 and "favicon" not in r.url else None)

    def open_run(status, has_text):
        page.goto(f"{BASE}/runs?status={status}&workflow=user.onboard")
        links = page.eval_on_selector_all("tbody tr a", "a => a.map(x => x.href)")
        for link in links:
            page.goto(link)
            if has_text in page.inner_text("#run"):
                return link
        raise AssertionError(f"no {status} run showing {has_text!r}")

    def shot(name):
        page.screenshot(path=f"{OUT}/{name}.png", full_page=True)

    open_run("waiting", "Attempt 1 failed")
    first = page.inner_text(".state")
    page.wait_for_timeout(4000)  # the page refreshes itself every 3 seconds
    assert page.inner_text(".state") != first, "live run did not refresh"
    shot("9-timeline-live-retry")

    open_run("waiting", "Sleeping")
    shot("10-timeline-sleeping")

    failed = open_run("failed", "SMTP timeout")
    shot("11-timeline-failed")
    try:
        open("mail-is-back", "w").close()
        page.click("button:has-text('Retry')")
        page.wait_for_selector("text=retry: done")
        artisan("workflow:recover")
        work()
        time.sleep(2)
        work()
        page.goto(failed)
        assert "completed" in page.inner_text("h1").lower(), "retried run did not complete"
        shot("12-timeline-after-retry")
        print("errors:", errors)
    finally:
        browser.close()
        if os.path.exists("mail-is-back"):
            os.remove("mail-is-back")
