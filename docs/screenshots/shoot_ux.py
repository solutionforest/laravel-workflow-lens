"""Dark mode, local time and keyboard shortcuts. Run from examples/app with a fresh database after
`serve --port=8123` and read-only off."""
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
    context = browser.new_context(viewport={"width": 1180, "height": 700}, timezone_id="Asia/Hong_Kong", color_scheme="light")
    page = context.new_page()
    page.on("dialog", lambda d: d.accept())
    errors = []
    page.on("response", lambda r: errors.append(f"{r.status} {r.url}") if r.status >= 400 and "favicon" not in r.url else None)
    page.on("pageerror", lambda e: errors.append(str(e)))
    theme = lambda: page.evaluate("document.documentElement.dataset.theme")
    first_time = lambda: page.locator("tbody time").first

    page.goto(BASE + "/runs")
    assert theme() == "light"
    utc = first_time().inner_text()

    # Local time: +8 hours, labelled with the zone, and it survives the 3s live refresh.
    page.click("[data-pref=zone]")
    local = first_time().inner_text()
    assert local != utc and int(local[11:13]) == (int(utc[11:13]) + 8) % 24, (utc, local)
    assert "asia/hong_kong" in page.locator("th [data-tz]").first.inner_text().lower()
    page.wait_for_timeout(4000)
    assert first_time().inner_text() == local, "refresh went back to UTC"
    assert first_time().get_attribute("title").endswith("UTC")

    # Keyboard: j/k move, the selection survives a refresh, Enter opens.
    selected = lambda: page.locator("tr.selected a.table-link").get_attribute("href")
    page.keyboard.press("j"); first = selected()
    page.keyboard.press("j"); second = selected()
    assert first != second
    page.keyboard.press("k"); assert selected() == first
    page.keyboard.press("j")
    page.wait_for_timeout(4000)
    assert selected() == second, "refresh lost the selection"
    page.keyboard.press("Enter"); page.wait_for_url("**" + second)
    assert page.url.endswith(second), (page.url, second)

    # "/" from another page goes to the search box; typing there is not a shortcut.
    page.goto(BASE + "/queues")
    page.keyboard.press("/")
    page.wait_for_url("**/runs#search")
    page.wait_for_function("document.activeElement.name === 'search'")
    page.keyboard.type("jk/")
    assert page.input_value("input[name=search]:visible") == "jk/"
    assert page.locator("tr.selected").count() == 0

    # Theme: kept across pages and htmx swaps of the whole body.
    page.goto(BASE + "/runs?workflow=order.fulfil")
    page.click("[data-pref=theme]"); page.click("[data-pref=theme]")
    assert theme() == "dark"
    assert page.evaluate("getComputedStyle(document.body).color") == "rgb(236, 235, 230)"
    page.goto(BASE + "/settings")
    assert theme() == "dark"
    page.click("button:has-text('Save changes')")
    page.wait_for_selector("text=Saved.")
    assert theme() == "dark" and page.inner_text("[data-pref=theme]").lower() == "theme: dark"
    assert page.inner_text("[data-pref=zone]").lower() == "time: local"

    page.goto(BASE)
    page.screenshot(path=f"{OUT}/34-dark-dashboard.png")
    page.goto(BASE + "/runs?workflow=report.build")
    page.locator("tbody tr a").first.click()
    page.screenshot(path=f"{OUT}/35-dark-run.png", full_page=True)
    page.goto(BASE + "/trends")
    page.screenshot(path=f"{OUT}/36-dark-metrics.png", full_page=True)

    # "auto" follows the operating system.
    page.click("[data-pref=theme]")
    assert theme() == "light"
    page.emulate_media(color_scheme="dark")
    page.wait_for_function("document.documentElement.dataset.theme === 'dark'")
    print("errors:", errors)
    browser.close()
