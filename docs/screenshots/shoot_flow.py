"""Flow chart screenshots from the example app. Run from examples/app with a fresh database after
`serve --port=8123`."""
import subprocess
import time
import urllib.request

from playwright.sync_api import sync_playwright

HOST = "http://127.0.0.1:8123"
BASE = HOST + "/workflows"
APP = "./target/debug/workflow-lens-example-app"
OUT = "../../docs/screenshots"

def work():
    subprocess.run([APP, "queue:work", "--stop-when-empty"], check=True, capture_output=True)

urllib.request.urlopen(HOST + "/start").read()
work()
time.sleep(2)  # the reference onboarding run's one-second nap
work()

with sync_playwright() as p:
    browser = p.chromium.launch()
    page = browser.new_page(viewport={"width": 1180, "height": 760})
    errors = []
    page.on("response", lambda r: errors.append(f"{r.status} {r.url}") if r.status >= 400 and "favicon" not in r.url else None)
    page.on("pageerror", lambda e: errors.append(str(e)))

    page.goto(BASE + "/runs?workflow=report.build")
    page.locator("tbody tr a").first.click()
    box = lambda name: page.locator(".flow g.node", has_text=name).locator("rect").bounding_box()
    sales, refunds, publish = box("fetch sales"), box("fetch refunds"), box("publish report")
    assert sales["y"] == refunds["y"] and sales["x"] != refunds["x"], (sales, refunds)
    assert publish["y"] > sales["y"]
    page.locator(".flow").screenshot(path=f"{OUT}/30-flow-parallel.png")

    # A run stopped on a retry, with the rest of the path expected.
    page.goto(BASE + "/runs?status=waiting&workflow=user.onboard")
    for link in page.eval_on_selector_all("tbody tr a", "a => a.map(x => x.href)"):
        page.goto(link)
        if "Attempt 1 failed" in page.inner_text("#run"):
            break
    assert page.locator(".flow g.node.active").count() == 1
    assert page.locator(".flow g.node.s-expected").count() >= 2
    page.wait_for_timeout(4000)  # the live refresh redraws the chart
    assert page.locator(".flow g.node.active").count() == 1
    page.locator(".flow").screenshot(path=f"{OUT}/31-flow-waiting.png")
    page.set_viewport_size({"width": 390, "height": 800})
    assert page.evaluate("document.querySelector('.flow').scrollWidth >= document.querySelector('.flow').clientWidth")
    print("errors:", errors)
    browser.close()
