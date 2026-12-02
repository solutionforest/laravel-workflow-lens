from playwright.sync_api import sync_playwright
B="http://127.0.0.1:8088/workflows"
F="0193f0a1-aaaa-7000-8000-00000000000"
with sync_playwright() as p:
    b=p.chromium.launch(); pg=b.new_page(viewport={"width":1100,"height":620})
    pg.on("dialog", lambda d: d.accept())
    def shot(n): pg.screenshot(path=f"shots/{n}.png")
    pg.goto(B); pg.wait_for_selector(".cards"); shot("1-dashboard")
    pg.goto(B+"/runs"); shot("2-runs-with-bulk-actions")
    pg.check(f"input[value='{F}2']"); pg.check(f"input[value='{F}5']")
    pg.click("text=Retry >> nth=0"); pg.wait_for_selector(".notice"); shot("3-after-bulk-retry")
    pg.goto(B+f"/runs/{F}3"); shot("4-waiting-run-resume")
    pg.fill("input[name=value]","true"); pg.click("text=Resume"); pg.wait_for_selector(".notice"); shot("5-after-resume")
    pg.goto(B+f"/runs/{F}4"); pg.click("text=Cancel"); pg.wait_for_selector(".notice"); shot("6-after-cancel")
    pg.goto(B+"/settings"); shot("7-settings")
    b.close()
