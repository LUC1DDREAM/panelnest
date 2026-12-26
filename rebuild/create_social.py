"""Generate PanelNest's link preview locally with Playwright and Chrome."""
from base64 import b64encode
from pathlib import Path
from playwright.sync_api import sync_playwright

ASSETS = Path(__file__).with_name('site-assets')


def svg(name):
    data = b64encode((ASSETS / name).read_bytes()).decode('ascii')
    return 'data:image/svg+xml;base64,' + data


def create():
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel='chrome', headless=True)
        page = browser.new_page(viewport={'width': 1200, 'height': 630})
        page.set_content(f"""<!doctype html><html data-theme="dark">
            <style>{(ASSETS/'site.css').read_text(encoding='utf-8')}
            .center {{padding:148px 0 0; height:630px}} h1 {{font-size:92px}}
            .center p {{font-size:32px}}</style>
            <section class="hero"><div class="scene"><img src="{svg('landscape.svg')}"></div>
            <div class="center"><img class="hero-icon" width="130" src="{svg('mark.svg')}">
            <h1>PanelNest</h1><p>Sources for Aidoku</p></div></section>""")
        page.evaluate("Promise.all(Array.from(document.images, img => img.decode()))")
        page.screenshot(path=str(ASSETS/'social.png'))
        browser.close()


if __name__ == '__main__':
    create()
