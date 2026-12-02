"""Queue health screenshots from the example app. Run from examples/app with a fresh database after
`serve --port=8123`. Starts and stops its own queue worker; takes about two minutes."""
import subprocess
import time
import urllib.request

from playwright.sync_api import sync_playwright

HOST = "http://127.0.0.1:8123"
BASE = HOST + "/workflows"
APP = "./target/debug/workflow-lens-example-app"
OUT = "../../docs/screenshots"

urllib.request.urlopen(HOST + "/start").read()
worker = None
with sync_playwright() as p:
    browser = p.chromium.launch()
    page = browser.new_page(viewport={"width": 1180, "height": 640})
    errors = []
    page.on("response", lambda r: errors.append(f"{r.status} {r.url}") if r.status >= 400 and "favicon" not in r.url else None)
    try:
        page.goto(BASE + "/queues")
        assert "no worker" in page.inner_text("#queues").lower()
        time.sleep(65)  # past the overdue grace period
        page.goto(BASE)
        banner = page.inner_text("[role=alert]")
        assert "No worker is serving `default`" in banner, banner
        page.goto(BASE + "/queues")
        page.screenshot(path=f"{OUT}/22-queues-no-worker.png", full_page=True)

        worker = subprocess.Popen([APP, "queue:work"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        time.sleep(20)
        page.goto(BASE + "/queues")
        text = page.inner_text("#queues")
        assert "healthy" in text.lower(), text
        page.screenshot(path=f"{OUT}/23-queues-healthy.png", full_page=True)

        worker.terminate()
        worker.wait(timeout=30)
        time.sleep(65)  # the heartbeat goes stale
        page.goto(BASE + "/queues")
        text = page.inner_text("#queues")
        assert "no worker" in text.lower() and "last worker reported" in text, text
        print("errors:", errors)
    finally:
        browser.close()
        if worker and worker.poll() is None:
            worker.terminate()
