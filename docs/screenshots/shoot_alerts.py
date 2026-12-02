"""Alert settings screenshot. Run from examples/app with a fresh database after `serve --port=8123`."""
from playwright.sync_api import sync_playwright

BASE = "http://127.0.0.1:8123/workflows"
OUT = "../../docs/screenshots"

with sync_playwright() as p:
    browser = p.chromium.launch()
    page = browser.new_page(viewport={"width": 1180, "height": 900})
    errors = []
    page.on("response", lambda r: errors.append(f"{r.status} {r.url}") if r.status >= 400 and "favicon" not in r.url else None)
    page.goto(BASE + "/settings")
    page.check("input[name=alerts_enabled]")
    page.fill("input[name=mail_to]", "ops@example.com")
    page.fill("input[name=min_runs]", "1")
    page.fill("input[name=failure_rate_percent]", "0")
    page.fill("input[name=overdue_threshold]", "0")
    page.fill("input[name=webhook_url]", "https://127.0.0.1:9/hooks/TOPSECRET")
    page.fill("textarea[name=workflow_rules]", "order.* failure_rate=10\nreport.* p95=100ms")
    page.click("button:has-text('Save changes')")
    page.wait_for_selector("text=Saved.")
    page.locator("textarea[name=workflow_rules]").scroll_into_view_if_needed()
    page.locator(".alert-grid").locator("xpath=..").screenshot(path=f"{OUT}/32-alert-rules.png")
    print("errors:", errors)
    browser.close()
