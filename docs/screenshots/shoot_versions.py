"""Version screenshots from the example app: two "deploys" of the queue worker. Run from
examples/app with a fresh database after `serve --port=8123`."""
import os
import subprocess
import urllib.request

from playwright.sync_api import sync_playwright

HOST = "http://127.0.0.1:8123"
BASE = HOST + "/workflows"
APP = "./target/debug/workflow-lens-example-app"
OUT = "../../docs/screenshots"

def deploy_and_run(version):
    urllib.request.urlopen(HOST + "/start").read()
    env = {**os.environ, "APP_VERSION": version}
    subprocess.run([APP, "queue:work", "--stop-when-empty"], check=True, capture_output=True, env=env)

deploy_and_run("a1b2c3d")
deploy_and_run("e4f5a6b")

with sync_playwright() as p:
    browser = p.chromium.launch()
    page = browser.new_page(viewport={"width": 1180, "height": 620})
    errors = []
    page.on("response", lambda r: errors.append(f"{r.status} {r.url}") if r.status >= 400 and "favicon" not in r.url else None)
    page.goto(BASE + "/failures")
    row = page.locator("tbody tr", has_text="charge card").inner_text().replace("\xa0", " ")
    assert "a1b2c3d ×1" in row and "e4f5a6b ×1" in row, row
    page.screenshot(path=f"{OUT}/27-failure-versions.png")
    page.goto(BASE + "/runs?status=failed&search=workflow%3Aorder.*")
    page.locator("tbody tr a").first.click()
    assert "e4f5a6b" in page.inner_text("main"), page.inner_text("main")
    print("errors:", errors)
    browser.close()
