"""Payload screenshot from the example app. Run from examples/app with a fresh database after
`serve --port=8123` and `show_payloads` on."""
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
    page = browser.new_page(viewport={"width": 1180, "height": 760})
    errors = []
    page.on("response", lambda r: errors.append(f"{r.status} {r.url}") if r.status >= 400 and "favicon" not in r.url else None)
    page.goto(BASE + "/runs?status=completed&workflow=order.fulfil")
    page.locator("tbody tr a").first.click()
    page.click("summary:has-text('Step: charge card')")
    text = page.inner_text("main")
    assert "ada@example.com" in text and "4242" not in page.content(), text
    page.evaluate("scrollTo(0, 0)")
    page.screenshot(path=f"{OUT}/24-payloads.png", full_page=True)

    # A waiting run refreshes itself; an opened block must stay open.
    page.goto(BASE + "/runs?status=waiting&workflow=expense.approval")
    page.locator("tbody tr a").first.click()
    page.wait_for_timeout(4000)
    assert page.locator("details.payload[open]").count() == 1, "refresh closed the payload"
    page.goto(BASE + "/settings")
    page.click("button:has-text('Save changes')")
    page.wait_for_selector("text=Saved.")
    assert page.is_checked("input[name=show_payloads]"), "saving lost the setting"
    print("errors:", errors)
    browser.close()
