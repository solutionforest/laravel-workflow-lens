"""Search and saved-view screenshot from the example app. Run from examples/app with a fresh database
after `serve --port=8123`."""
import subprocess
import urllib.request

from playwright.sync_api import sync_playwright

HOST = "http://127.0.0.1:8123"
BASE = HOST + "/workflows"
APP = "./target/debug/workflow-lens-example-app"
OUT = "../../docs/screenshots"

urllib.request.urlopen(HOST + "/start").read()
subprocess.run([APP, "queue:work", "--stop-when-empty"], check=True, capture_output=True)

with sync_playwright() as p:
    browser = p.chromium.launch()
    page = browser.new_page(viewport={"width": 1180, "height": 700})
    page.on("dialog", lambda d: d.accept())
    errors = []
    page.on("response", lambda r: errors.append(f"{r.status} {r.url}") if r.status >= 400 and "favicon" not in r.url else None)
    rows = lambda: page.locator("tbody tr").count()
    page.goto(BASE + "/runs")
    page.fill("input[name=search]:visible", "status:failed workflow:order.* channel:partner")
    page.click("button:has-text('Apply')")
    page.wait_for_load_state()
    assert rows() == 1, page.inner_text("main")
    page.fill("input[aria-label='View name']", "Failed partner orders")
    page.click("button:has-text('Save view')")
    page.wait_for_selector("text=Saved view Failed partner orders.")
    assert rows() == 1 and page.locator("header nav").count() == 1
    page.screenshot(path=f"{OUT}/25-search-saved-view.png", full_page=True)
    page.goto(BASE + "/runs")
    assert rows() > 1
    page.click(".view a")
    page.wait_for_load_state()
    page.wait_for_timeout(4000)  # the live refresh must keep the filter
    assert rows() == 1, "view or refresh lost the filter"
    page.click(".view button")
    page.wait_for_selector("text=Deleted view")
    assert page.locator(".view").count() == 0
    page.goto(BASE + "/runs?search=workflow%3Auser.*")
    assert rows() == 4, rows()
    print("errors:", errors)
    browser.close()
