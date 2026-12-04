"""Generate the Open Graph image (site/og-image.png, 1200x630), GitHub Social Preview
(docs/social-preview.png, 1280x640), and README cover banner (docs/cover.png, 1280x560)
using the crate's embedded Instrument Sans and IBM Plex Mono fonts."""
from pathlib import Path
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[2]
FONTS_CSS = (ROOT / "assets" / "fonts.css").read_text()

TARGETS = [
    (ROOT / "site" / "og-image.png", 1200, 630, 38),
    (ROOT / "docs" / "social-preview.png", 1280, 640, 46),
    (ROOT / "docs" / "cover.png", 1280, 560, 28),
]


def render_html(width: int, height: int, pad: int) -> str:
    h1_size = 50 if height >= 630 else 46
    sub_size = 19 if height >= 630 else 18
    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<style>
{FONTS_CSS}
* {{ box-sizing: border-box; margin: 0; padding: 0 }}
body {{
  width: {width}px;
  height: {height}px;
  background: radial-gradient(circle at 12% 15%, #fff3ec 0%, #fdfdfc 52%, #f5f4f0 100%);
  color: #1b1b18;
  font-family: "Instrument Sans", sans-serif;
  display: flex;
  align-items: stretch;
  padding: {pad}px;
}}
.frame {{
  flex: 1;
  background: #ffffff;
  border: 1px solid #d7d6d2;
  box-shadow: 0 22px 50px rgba(27, 27, 24, 0.06);
  display: grid;
  grid-template-rows: auto 1fr auto;
}}
.top {{
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 20px 38px;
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
.top-tags {{
  display: flex;
  align-items: center;
  gap: 10px;
}}
.tag {{
  font: 500 12.5px/1 "IBM Plex Mono", monospace;
  letter-spacing: .07em;
  text-transform: uppercase;
  padding: 7px 12px;
  border: 1px solid #d7d6d2;
  color: #5c5b57;
  background: #fdfdfc;
}}
.tag.accent {{
  border-color: rgba(245, 48, 3, 0.35);
  color: #f53003;
  background: rgba(245, 48, 3, 0.05);
}}
.main {{
  display: grid;
  grid-template-columns: 1.16fr 0.84fr;
}}
.left {{
  padding: 36px 38px;
  border-right: 1px solid #e9e8e6;
  display: flex;
  flex-direction: column;
  justify-content: center;
}}
.eyebrow {{
  font: 500 12.5px/1 "IBM Plex Mono", monospace;
  letter-spacing: .09em;
  text-transform: uppercase;
  color: #f53003;
  margin-bottom: 14px;
}}
h1 {{
  font-size: {h1_size}px;
  line-height: 1.07;
  font-weight: 600;
  letter-spacing: -.04em;
  margin-bottom: 18px;
}}
h1 em {{
  font-style: normal;
  color: #f53003;
}}
.sub {{
  font-size: {sub_size}px;
  line-height: 1.5;
  color: #5c5b57;
  max-width: 540px;
}}
.pill-row {{
  margin-top: 22px;
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}}
.pill {{
  font: 500 11.5px/1 "IBM Plex Mono", monospace;
  padding: 6px 10px;
  border: 1px solid #e4e2dc;
  background: #fafaf8;
  color: #4b4a46;
}}
.right {{
  padding: 28px 32px;
  background: #fafaf9;
  display: flex;
  flex-direction: column;
  justify-content: center;
  gap: 14px;
}}
.panel {{
  background: #ffffff;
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
.live i {{ width: 7px; height: 7px; border-radius: 50%; background: #10b981; display: inline-block }}
.row {{ margin-bottom: 11px }}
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
.track {{ height: 7px; background: #eceae5 }}
.bar {{ height: 100% }}
.stats {{
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: 1px;
  background: #e9e8e6;
  border: 1px solid #e9e8e6;
}}
.stat {{
  background: #ffffff;
  padding: 13px 15px;
}}
.stat span {{
  display: block;
  font: 500 10px/1 "IBM Plex Mono", monospace;
  letter-spacing: .08em;
  text-transform: uppercase;
  color: #8a8983;
  margin-bottom: 7px;
}}
.stat b {{
  font-size: 23px;
  font-weight: 600;
  letter-spacing: -.03em;
}}
.bottom {{
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 16px 38px;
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
      <div class="top-tags">
        <span class="tag accent">Horizon-style UI</span>
        <span class="tag">v0.4.0 · Laravel Rust 0.2.0</span>
      </div>
    </div>
    <div class="main">
      <div class="left">
        <p class="eyebrow">Durable Workflow Dashboard</p>
        <h1>Observe &amp; recover<br><em>Laravel Rust</em> workflows.</h1>
        <p class="sub">One service provider, zero frontend build. Inspect Gantt timelines, sleeping and waiting runs, grouped failures, SVG trends, and Prometheus at <code>/workflows</code>.</p>
        <div class="pill-row">
          <span class="pill">One-line ServiceProvider</span>
          <span class="pill">Gantt Timelines</span>
          <span class="pill">Alerts &amp; Prometheus</span>
          <span class="pill">MIT</span>
        </div>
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
      <span>solutionforest/laravel-workflow-lens</span>
    </div>
  </div>
</body>
</html>
"""


with sync_playwright() as p:
    browser = p.chromium.launch()
    for out_path, width, height, pad in TARGETS:
        page = browser.new_page(viewport={"width": width, "height": height}, device_scale_factor=1)
        page.set_content(render_html(width, height, pad), wait_until="load")
        page.screenshot(path=str(out_path))
        page.close()
        print(f"wrote {out_path} ({width}x{height})")
    browser.close()
