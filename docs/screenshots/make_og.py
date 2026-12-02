"""Generate the 1200x630 Open Graph social share image (site/og-image.png) using the crate's
embedded Instrument Sans and IBM Plex Mono fonts so it matches the laravel.com aesthetic."""
from pathlib import Path
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[2]
FONTS_CSS = (ROOT / "assets" / "fonts.css").read_text()
OUT = ROOT / "site" / "og-image.png"

HTML = f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<style>
{FONTS_CSS}
* {{ box-sizing: border-box; margin: 0; padding: 0 }}
body {{
  width: 1200px;
  height: 630px;
  background: #fdfdfc;
  color: #1b1b18;
  font-family: "Instrument Sans", sans-serif;
  display: flex;
  align-items: stretch;
  padding: 40px;
}}
.frame {{
  flex: 1;
  background: #fff;
  border: 1px solid #d7d6d2;
  display: grid;
  grid-template-rows: auto 1fr auto;
}}
.top {{
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 24px 40px;
  border-bottom: 1px solid #e9e8e6;
}}
.brand {{
  display: flex;
  align-items: center;
  gap: 12px;
  font-size: 20px;
  font-weight: 600;
  letter-spacing: -.02em;
}}
.tag {{
  font: 500 13px/1 "IBM Plex Mono", monospace;
  letter-spacing: .08em;
  text-transform: uppercase;
  padding: 7px 12px;
  border: 1px solid #d7d6d2;
  color: #5c5b57;
  background: #fdfdfc;
}}
.main {{
  display: grid;
  grid-template-columns: 1.15fr 0.85fr;
}}
.left {{
  padding: 44px 40px;
  border-right: 1px solid #e9e8e6;
  display: flex;
  flex-direction: column;
  justify-content: center;
}}
.eyebrow {{
  font: 500 13px/1 "IBM Plex Mono", monospace;
  letter-spacing: .09em;
  text-transform: uppercase;
  color: #f53003;
  margin-bottom: 18px;
}}
h1 {{
  font-size: 52px;
  line-height: 1.08;
  font-weight: 600;
  letter-spacing: -.04em;
  margin-bottom: 20px;
}}
.sub {{
  font-size: 20px;
  line-height: 1.5;
  color: #5c5b57;
  max-width: 520px;
}}
.right {{
  padding: 36px 34px;
  background: #fafaf9;
  display: flex;
  flex-direction: column;
  justify-content: center;
  gap: 14px;
}}
.panel {{
  background: #fff;
  border: 1px solid #e9e8e6;
  padding: 18px 20px;
}}
.panel-head {{
  display: flex;
  justify-content: space-between;
  font: 500 11px/1 "IBM Plex Mono", monospace;
  letter-spacing: .08em;
  text-transform: uppercase;
  color: #8a8983;
  margin-bottom: 14px;
}}
.live {{ display: inline-flex; align-items: center; gap: 6px; color: #1b1b18 }}
.live i {{ width: 6px; height: 6px; background: #10b981; display: inline-block }}
.row {{ margin-bottom: 12px }}
.row:last-child {{ margin-bottom: 0 }}
.row-top {{
  display: flex;
  justify-content: space-between;
  font-size: 13px;
  font-weight: 500;
  margin-bottom: 6px;
}}
.row-top span:last-child {{
  font: 500 11px/1 "IBM Plex Mono", monospace;
  color: #8a8983;
}}
.track {{ height: 7px; background: #e9e8e6 }}
.bar {{ height: 100% }}
.stats {{
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: 1px;
  background: #e9e8e6;
  border: 1px solid #e9e8e6;
}}
.stat {{
  background: #fff;
  padding: 14px 16px;
}}
.stat span {{
  display: block;
  font: 500 10px/1 "IBM Plex Mono", monospace;
  letter-spacing: .08em;
  text-transform: uppercase;
  color: #8a8983;
  margin-bottom: 8px;
}}
.stat b {{
  font-size: 24px;
  font-weight: 600;
  letter-spacing: -.03em;
}}
.bottom {{
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 18px 40px;
  border-top: 1px solid #e9e8e6;
  font: 500 12px/1 "IBM Plex Mono", monospace;
  letter-spacing: .07em;
  text-transform: uppercase;
  color: #8a8983;
}}
.dbs {{ color: #1b1b18 }}
</style>
</head>
<body>
  <div class="frame">
    <div class="top">
      <div class="brand">
        <svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6">
          <circle cx="10" cy="10" r="6.5"/>
          <path d="M14.8 14.8 21 21"/>
          <rect x="8" y="8" width="4" height="4" fill="#f53003" stroke="none"/>
        </svg>
        <span>Workflow Lens</span>
      </div>
      <span class="tag">v0.2.1 · Laravel Rust 0.1.4</span>
    </div>
    <div class="main">
      <div class="left">
        <p class="eyebrow">Durable Workflow Dashboard</p>
        <h1>Observe &amp; recover Laravel Rust workflows.</h1>
        <p class="sub">Gantt step timelines, sleeping &amp; waiting boards, grouped failure recovery, SVG metrics, Slack alerts, and Prometheus — zero frontend build.</p>
      </div>
      <div class="right">
        <div class="panel">
          <div class="panel-head"><span>user.onboard · timeline</span><span class="live"><i></i>LIVE</span></div>
          <div class="row">
            <div class="row-top"><span>01 create account</span><span>300ms</span></div>
            <div class="track"><div class="bar" style="margin-left:0%;width:14%;background:#10b981"></div></div>
          </div>
          <div class="row">
            <div class="row-top"><span>02 provision workspace</span><span>900ms</span></div>
            <div class="track"><div class="bar" style="margin-left:14%;width:26%;background:#10b981"></div></div>
          </div>
          <div class="row">
            <div class="row-top"><span>03 send welcome</span><span>retry in 1m 52s</span></div>
            <div class="track"><div class="bar" style="margin-left:40%;width:45%;background:#f59e0b"></div></div>
          </div>
          <div class="row">
            <div class="row-top"><span style="color:#8a8983">04 sleep 1 · expected</span><span>sleep</span></div>
            <div class="track"></div>
          </div>
        </div>
        <div class="stats">
          <div class="stat"><span>Success</span><b style="color:#10b981">96.4%</b></div>
          <div class="stat"><span>p95</span><b>1.4s</b></div>
          <div class="stat"><span>Overdue</span><b style="color:#f53003">0</b></div>
        </div>
      </div>
    </div>
    <div class="bottom">
      <span class="dbs">SQLite · PostgreSQL 16 · MySQL 8 · MariaDB 10.11</span>
      <span>solutionforest/workflow-lens</span>
    </div>
  </div>
</body>
</html>
"""

with sync_playwright() as p:
    browser = p.chromium.launch()
    page = browser.new_page(viewport={"width": 1200, "height": 630}, device_scale_factor=1)
    page.set_content(HTML, wait_until="load")
    page.screenshot(path=str(OUT))
    browser.close()
print(f"wrote {OUT}")
