"""Trace-link screenshot from the example app. Run from examples/app after `serve --port=8123`
with a fresh database and read-only off."""
import subprocess
import urllib.request

from playwright.sync_api import sync_playwright

HOST = "http://127.0.0.1:8123"
BASE = HOST + "/workflows"
APP = "./target/debug/workflow-lens-example-app"
OUT = "../../docs/screenshots"
TEMPLATE = "http://localhost:16686/search?service=lens-example&tags=%7B%22workflow.run%22%3A%22{run_id}%22%7D"

urllib.request.urlopen(HOST + "/start").read()
subprocess.run([APP, "queue:work", "--stop-when-empty"], check=True, capture_output=True)

with sync_playwright() as p:
    browser = p.chromium.launch()
    page = browser.new_page(viewport={"width": 1180, "height": 420})
    errors = []
    page.on("response", lambda r: errors.append(f"{r.status} {r.url}") if r.status >= 400 and "favicon" not in r.url else None)
    page.goto(BASE + "/settings")
    page.fill("input[name=trace_url]", TEMPLATE)
    page.click("button:has-text('Save changes')")
    page.wait_for_selector("text=Saved.")
    page.goto(BASE + "/runs?status=failed&search=workflow%3Aorder.*")
    page.locator("tbody tr a").first.click()
    run = page.url.rsplit("/", 1)[1]
    href = page.get_attribute("a:has-text('Open trace')", "href")
    assert run in href and "{" not in href, href
    page.screenshot(path=f"{OUT}/26-trace-link.png")
    print("run:", run)
    print("errors:", errors)
    browser.close()
