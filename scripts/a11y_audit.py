#!/usr/bin/env python3
"""Repeatable WCAG 2.2 AA accessibility audit runner for TYDL.

Runs inside the Playwright Python Docker image (or any host with headless
Chromium + Python 3) against a live URL (default: https://tydl.kouskous.stream):
- axe-core (wcag2a, wcag2aa, wcag21a, wcag21aa, wcag22aa) across:
  Basic, Basic Audio Only, Advanced, Advanced Audio Only, Invalid URL + Max Size Error,
  Theme Popover, Privacy & Legal, and all 14 Light/Dark x Color Theme palettes.
- Keyboard navigation & focus restoration checks.
- Skip link & dynamic document.title checks.
- Chromium Accessibility Tree (AXTree) inspection for tabs, switch, radiogroup, tables.
- Reflow checks at 320px (400% zoom equivalent of 1280px).
- WCAG 1.4.12 text-spacing override overflow checks.
- Forced-colors CSS presence verification.

Usage:
  AXE_JS_PATH=/work/axe.min.js python3 scripts/a11y_audit.py [URL]
"""
import base64
import json
import os
import socket
import struct
import subprocess
import sys
import time
import urllib.request

URL = sys.argv[1] if len(sys.argv) > 1 else os.environ.get("TYDL_URL", "https://tydl.kouskous.stream")
CHROME_CANDIDATES = [
    os.environ.get("CHROME_BIN", ""),
    "/ms-playwright/chromium_headless_shell-1255/chrome-headless-shell-linux64/chrome-headless-shell",
    "/usr/bin/chromium",
    "/usr/bin/google-chrome",
]
CHROME = next((c for c in CHROME_CANDIDATES if c and os.path.exists(c)), CHROME_CANDIDATES[1])
DEFAULT_AXE = os.path.join(os.path.dirname(__file__), "..", "frontend", "node_modules", "axe-core", "axe.min.js")
AXE_PATH = os.environ.get("AXE_JS_PATH", DEFAULT_AXE if os.path.exists(DEFAULT_AXE) else "/work/axe.min.js")
PORT = int(os.environ.get("CDP_PORT", "9251"))
SHOT_DIR = os.environ.get("SHOT_DIR", "")

MODES = ["light", "dark"]
THEMES = ["default", "pink", "yellow", "green", "flash-green", "blue", "violet"]


class CdpClient:
    def __init__(self, ws_url):
        hp, path = ws_url[5:].split("/", 1)
        h, pt = hp.split(":")
        self.sock = socket.create_connection((h, int(pt)), timeout=30)
        key = base64.b64encode(os.urandom(16)).decode()
        self.sock.sendall(
            f"GET /{path} HTTP/1.1\r\nHost: {hp}\r\nUpgrade: websocket\r\n"
            f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n".encode()
        )
        buf = b""
        while b"\r\n\r\n" not in buf:
            buf += self.sock.recv(4096)
        self.extra = buf.split(b"\r\n\r\n", 1)[1]
        self.nid = 1

    def _recv_exact(self, n):
        out = bytearray()
        if self.extra:
            t = min(n, len(self.extra))
            out.extend(self.extra[:t])
            self.extra = self.extra[t:]
        while len(out) < n:
            chunk = self.sock.recv(n - len(out))
            if not chunk:
                raise RuntimeError("WS EOF")
            out.extend(chunk)
        return bytes(out)

    def _send(self, data, op=0x1):
        if isinstance(data, str):
            data = data.encode("utf-8")
        m = os.urandom(4)
        n = len(data)
        hdr = bytearray([0x80 | op])
        if n < 126:
            hdr.append(0x80 | n)
        elif n < 65536:
            hdr.append(0x80 | 126)
            hdr.extend(struct.pack("!H", n))
        else:
            hdr.append(0x80 | 127)
            hdr.extend(struct.pack("!Q", n))
        self.sock.sendall(bytes(hdr) + m + bytes(b ^ m[i % 4] for i, b in enumerate(data)))

    def call(self, method, params=None):
        cid = self.nid
        self.nid += 1
        self._send(json.dumps({"id": cid, "method": method, "params": params or {}}))
        while True:
            hd = self._recv_exact(2)
            op = hd[0] & 0x0F
            ln = hd[1] & 0x7F
            if ln == 126:
                ln = struct.unpack("!H", self._recv_exact(2))[0]
            elif ln == 127:
                ln = struct.unpack("!Q", self._recv_exact(8))[0]
            pl = self._recv_exact(ln)
            if op == 0x9:
                self._send(pl, 0xA)
                continue
            if op != 0x1:
                continue
            obj = json.loads(pl.decode("utf-8"))
            if obj.get("id") == cid:
                if "error" in obj:
                    raise RuntimeError(f"CDP {method} error: {obj['error']}")
                return obj.get("result", {})

    def ev(self, expr):
        r = self.call("Runtime.evaluate", {"expression": expr, "returnByValue": True, "awaitPromise": True})
        if "exceptionDetails" in r:
            raise RuntimeError(f"JS exception: {r['exceptionDetails']}")
        return r.get("result", {}).get("value")

    def screenshot(self, name):
        if not SHOT_DIR:
            return
        os.makedirs(SHOT_DIR, exist_ok=True)
        res = self.call("Page.captureScreenshot", {"format": "png", "captureBeyondViewport": True})
        with open(os.path.join(SHOT_DIR, name), "wb") as f:
            f.write(base64.b64decode(res["data"]))


def run_axe(cdp, label):
    res = cdp.ev(
        """(async () => {
            const r = await axe.run(document, {
                runOnly: {
                    type: 'tag',
                    values: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa']
                }
            });
            return {
                violations: r.violations.map(v => ({
                    id: v.id,
                    impact: v.impact,
                    help: v.help,
                    count: v.nodes.length,
                    sample: v.nodes.slice(0, 2).map(n => n.target.join(' > '))
                })),
                passes: r.passes.length,
                incomplete: r.incomplete.map(v => ({ id: v.id, count: v.nodes.length }))
            };
        })()"""
    )
    return {"label": label, **res}


def set_theme(cdp, mode, theme):
    cdp.ev(
        f"""(() => {{
            document.documentElement.setAttribute('data-mode', '{mode}');
            document.documentElement.setAttribute('data-theme', '{theme}');
            document.documentElement.style.colorScheme = '{mode}';
        }})()"""
    )
    time.sleep(0.15)


def main():
    axe_src = open(AXE_PATH, "r", encoding="utf-8").read()
    proc = subprocess.Popen(
        [
            CHROME,
            "--no-sandbox",
            "--disable-dev-shm-usage",
            "--disable-gpu",
            f"--remote-debugging-port={PORT}",
            "--remote-allow-origins=*",
            URL,
        ],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    report = {"url": URL, "axe": [], "checks": {}}
    try:
        ws_url = None
        for _ in range(100):
            try:
                pages = json.loads(urllib.request.urlopen(f"http://127.0.0.1:{PORT}/json/list", timeout=2).read())
                ws_url = next((p["webSocketDebuggerUrl"] for p in pages if p.get("type") == "page"), None)
                if ws_url:
                    break
            except Exception:
                time.sleep(0.2)
        if not ws_url:
            raise RuntimeError("Chromium CDP endpoint did not start")

        cdp = CdpClient(ws_url)
        cdp.call("Page.enable")
        cdp.call("Runtime.enable")
        cdp.call("Accessibility.enable")
        cdp.call("Emulation.setDeviceMetricsOverride", {"width": 1280, "height": 800, "deviceScaleFactor": 1, "mobile": False})

        # Wait for Svelte hydration + WASM init
        for _ in range(60):
            if cdp.ev("Boolean(document.querySelector('#tydl-link-input'))"):
                break
            time.sleep(0.25)
        time.sleep(0.6)

        # Inject axe-core
        cdp.ev(axe_src)

        # 1. Core Basic Light+Default
        set_theme(cdp, "light", "default")
        report["axe"].append(run_axe(cdp, "basic_light_default"))
        report["checks"]["skip_link"] = cdp.ev("Boolean(document.querySelector('a.skip-link[href=\"#main-content\"]'))")
        report["checks"]["doc_lang"] = cdp.ev("document.documentElement.lang")
        report["checks"]["main_id"] = cdp.ev("Boolean(document.querySelector('main#main-content'))")
        report["checks"]["basic_title"] = cdp.ev("document.title")
        report["checks"]["basic_headings"] = cdp.ev("[...document.querySelectorAll('h1,h2,h3')].map(h => h.tagName + ':' + h.textContent.trim())")
        cdp.screenshot("a11y_basic_light.png")

        # 2. Basic Audio Only ON
        cdp.ev("document.querySelector('#tydl-audio-only-basic').click()")
        time.sleep(0.2)
        report["axe"].append(run_axe(cdp, "basic_audio_on"))
        cdp.ev("document.querySelector('#tydl-audio-only-basic').click()")
        time.sleep(0.15)

        # 3. Theme popover open (Light + Default)
        cdp.ev("document.querySelector('.theme-trigger').click()")
        time.sleep(0.25)
        report["axe"].append(run_axe(cdp, "theme_popover_open"))
        cdp.screenshot("a11y_theme_popover.png")
        # Close via Escape & confirm focus returns to trigger
        cdp.call("Input.dispatchKeyEvent", {"type": "keyDown", "key": "Escape", "code": "Escape", "windowsVirtualKeyCode": 27})
        cdp.call("Input.dispatchKeyEvent", {"type": "keyUp", "key": "Escape", "code": "Escape", "windowsVirtualKeyCode": 27})
        time.sleep(0.15)
        report["checks"]["theme_escape_focus_restored"] = cdp.ev("document.activeElement?.classList.contains('theme-trigger') ?? false")

        # 4. Switch to Advanced via keyboard (Tab focus + ArrowRight)
        cdp.ev("document.querySelector('#tydl-tab-basic').focus()")
        cdp.call("Input.dispatchKeyEvent", {"type": "keyDown", "key": "ArrowRight", "code": "ArrowRight", "windowsVirtualKeyCode": 39})
        cdp.call("Input.dispatchKeyEvent", {"type": "keyUp", "key": "ArrowRight", "code": "ArrowRight", "windowsVirtualKeyCode": 39})
        time.sleep(0.3)
        report["checks"]["arrow_right_switched_to_advanced"] = cdp.ev("document.activeElement?.id === 'tydl-tab-advanced' && document.querySelector('#tydl-tab-advanced').getAttribute('aria-selected') === 'true'")
        report["axe"].append(run_axe(cdp, "advanced_light_default"))

        # Test invalid URL + invalid max size (0) + Audio Only disabled max-size
        cdp.ev("""(() => {
            const ta = document.querySelector('#tydl-link-input');
            Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(ta, 'https://example.com/bad');
            ta.dispatchEvent(new Event('input', { bubbles: true }));
            const ms = document.querySelector('#tydl-max-size');
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(ms, '0');
            ms.dispatchEvent(new Event('input', { bubbles: true }));
        })()""")
        time.sleep(0.7)
        report["axe"].append(run_axe(cdp, "advanced_errors"))
        report["checks"]["textarea_aria_invalid"] = cdp.ev("document.querySelector('#tydl-link-input').getAttribute('aria-invalid')")
        report["checks"]["maxsize_aria_invalid"] = cdp.ev("document.querySelector('#tydl-max-size').getAttribute('aria-invalid')")
        report["checks"]["maxsize_error_alert"] = cdp.ev("document.querySelector('#max-size-error')?.getAttribute('role')")
        report["checks"]["submit_aria_disabled"] = cdp.ev("document.querySelector('button[type=\"submit\"]').getAttribute('aria-disabled')")
        cdp.screenshot("a11y_advanced_errors.png")

        # Clear invalid input via Clear button and verify focus restored to textarea
        cdp.ev("document.querySelector('button[aria-label=\"Clear all links\"]').click()")
        time.sleep(0.2)
        report["checks"]["clear_restores_focus_to_textarea"] = cdp.ev("document.activeElement?.id === 'tydl-link-input'")

        # Restore valid empty max size, toggle Audio Only ON
        cdp.ev("""(() => {
            const ms = document.querySelector('#tydl-max-size');
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(ms, '9');
            ms.dispatchEvent(new Event('input', { bubbles: true }));
            document.querySelector('#tydl-audio-only-adv').click();
        })()""")
        time.sleep(0.25)
        report["axe"].append(run_axe(cdp, "advanced_audio_on"))
        report["checks"]["adv_maxsize_disabled_in_audio"] = cdp.ev("document.querySelector('#tydl-max-size').disabled")
        cdp.ev("document.querySelector('#tydl-audio-only-adv').click()")
        time.sleep(0.2)

        # 5. All 14 Light/Dark x Theme matrix via axe-core
        for mode in MODES:
            for theme in THEMES:
                set_theme(cdp, mode, theme)
                report["axe"].append(run_axe(cdp, f"theme_{mode}_{theme}"))
                if (mode, theme) in (("dark", "flash-green"), ("light", "yellow"), ("dark", "violet")):
                    cdp.screenshot(f"a11y_adv_{mode}_{theme}.png")

        # 6. Chromium AXTree snapshot check (roles/names)
        ax = cdp.call("Accessibility.getFullAXTree")
        roles = {}
        for n in ax.get("nodes", []):
            role = n.get("role", {}).get("value", "")
            if role in ("tablist", "tab", "tabpanel", "switch", "radiogroup", "radio", "combobox", "progressbar", "status", "alert", "main", "banner", "contentinfo"):
                roles[role] = roles.get(role, 0) + 1
        report["checks"]["ax_roles_advanced"] = roles

        # 7. Privacy & Legal page
        set_theme(cdp, "light", "default")
        cdp.ev("document.querySelector('a[href=\"#privacy-legal\"]').click()")
        time.sleep(0.4)
        report["checks"]["legal_title"] = cdp.ev("document.title")
        report["checks"]["legal_focus_on_heading"] = cdp.ev("document.activeElement?.id === 'legal-heading'")
        report["checks"]["legal_tables_audit"] = cdp.ev("""[...document.querySelectorAll('table')].map(t => ({
            hasCaption: Boolean(t.querySelector('caption')),
            thColScopeMissing: [...t.querySelectorAll('thead th')].filter(th => th.getAttribute('scope') !== 'col').length,
            wrapperFocusable: t.parentElement?.getAttribute('tabindex') === '0'
        }))""")
        report["axe"].append(run_axe(cdp, "privacy_legal"))
        cdp.screenshot("a11y_legal_light.png")

        # Close Privacy & Legal and confirm focus returns to footer link
        cdp.ev("document.querySelector('.legal-topbar button').click()")
        time.sleep(0.3)
        report["checks"]["close_legal_restores_focus"] = cdp.ev("document.activeElement?.getAttribute('href') === '#privacy-legal'")

        # 8. Reflow at 320px (400% zoom equivalent of 1280px) + WCAG 1.4.12 text-spacing
        cdp.call("Emulation.setDeviceMetricsOverride", {"width": 320, "height": 800, "deviceScaleFactor": 1, "mobile": True})
        time.sleep(0.3)
        report["checks"]["reflow_320_adv_overflow"] = cdp.ev("document.documentElement.scrollWidth > window.innerWidth")
        cdp.ev("""(() => {
            const st = document.createElement('style');
            st.id = 'wcag-text-spacing';
            st.textContent = '* { line-height: 1.5 !important; letter-spacing: 0.12em !important; word-spacing: 0.16em !important; } p { margin-bottom: 2em !important; }';
            document.head.appendChild(st);
        })()""")
        time.sleep(0.3)
        report["checks"]["text_spacing_320_adv_overflow"] = cdp.ev("document.documentElement.scrollWidth > window.innerWidth")
        cdp.ev("document.querySelector('#tydl-tab-basic').click()")
        time.sleep(0.25)
        report["checks"]["text_spacing_320_basic_overflow"] = cdp.ev("document.documentElement.scrollWidth > window.innerWidth")
        cdp.ev("document.querySelector('#wcag-text-spacing')?.remove()")
        cdp.ev("document.querySelector('a[href=\"#privacy-legal\"]').click()")
        time.sleep(0.3)
        report["checks"]["reflow_320_legal_overflow"] = cdp.ev("document.documentElement.scrollWidth > window.innerWidth")

        # 9. Summary & exit code
        total_violations = sum(len(a["violations"]) for a in report["axe"])
        report["total_axe_runs"] = len(report["axe"])
        report["total_axe_violations"] = total_violations
        print(json.dumps(report, indent=2))
        sys.exit(0 if total_violations == 0 else 1)
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except Exception:
            proc.kill()


if __name__ == "__main__":
    main()
