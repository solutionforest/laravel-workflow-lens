"""Screenshots of the dashboard on the example app, driving real actions. Run from examples/app
after `serve --port=8123`, `GET /start` and `queue:work --stop-when-empty`, with read-only off."""
import subprocess
from playwright.sync_api import sync_playwright

import os
BASE = os.environ.get("LENS_BASE", "http://127.0.0.1:8123/workflows")
APP = "./target/debug/workflow-lens-example-app"
OUT = "../../docs/screenshots"

def artisan(*args):
    subprocess.run([APP, *args], check=True, capture_output=True)

with sync_playwright() as p:
    browser = p.chromium.launch()
    page = browser.new_page(viewport={"width": 1180, "height": 760})
    page.on("dialog", lambda d: d.accept())
    errors = []
    page.on("response", lambda r: errors.append(f"{r.status} {r.url}") if r.status >= 400 and "favicon" not in r.url else None)
    shot = lambda name: page.screenshot(path=f"{OUT}/{name}.png")
    page.goto(BASE); page.wait_for_selector(".cards"); shot("1-dashboard")
    page.goto(BASE + "/catalog"); shot("2-workflows")
    page.goto(BASE + "/runs"); shot("2-runs")
    page.goto(BASE + "/runs?status=failed&workflow=order.fulfil"); page.click("tbody tr a"); shot("3-failed-run")
    open("gateway-is-back", "w").close()
    page.click("button:has-text('Retry')"); page.wait_for_selector("text=retry: done"); shot("4-after-retry")
    failed_url = page.url.removesuffix("/retry")
    artisan("workflow:recover"); artisan("queue:work", "--stop-when-empty")
    page.goto(BASE + "/runs?status=waiting&workflow=expense.approval"); page.click("tbody tr a"); shot("5-waiting-run")
    waiting_url = page.url
    page.fill("input[name=value]", "true"); page.click("button:has-text('Resume')"); page.wait_for_selector("text=resume: done")
    artisan("queue:work", "--stop-when-empty")
    page.goto(waiting_url); assert "completed" in page.inner_text("h1").lower(), "resume did not complete the run"
    page.goto(BASE + "/runs?workflow=email.drip"); page.click("tbody tr a")
    page.click("button:has-text('Cancel run')"); page.wait_for_selector("text=cancel: done")
    page.goto(BASE + "/runs"); shot("6-runs-after-actions")
    page.goto(BASE + "/settings"); shot("7-settings")
    page.click("button:has-text('Save changes')"); page.wait_for_selector("text=Saved.")
    # Prune every finished run: the cancelled one stays searchable as an archived summary.
    artisan("workflow:prune", "--hours=0")
    page.goto(BASE + "/runs?workflow=email.drip"); page.wait_for_selector("text=Archived"); page.click("tbody tr a"); shot("8-archived-run")
    print("errors:", errors)
    browser.close()
