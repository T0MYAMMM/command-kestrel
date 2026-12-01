#!/usr/bin/env python3
"""Take README/gallery screenshots of a running Command Kestrel dashboard.

Usage:
    python3 scripts/screenshots.py --url http://127.0.0.1:8796 --name macos

Saves docs/screenshots/<name>-<page>.jpg for every page the platform shows
(the Battery tab is skipped when the machine has no battery), plus the Review
dialog of the first recommendation when there is one. Needs the Python
`playwright` package and its Chromium (`python -m playwright install chromium`).
The dashboard must already run; this script never approves anything.
"""

from __future__ import annotations

import argparse
import logging
import time
from pathlib import Path

from playwright.sync_api import Page, sync_playwright

PAGES = ["command", "storage", "memory", "processes", "battery", "actions", "log"]
# The Hardware page still has the route id "battery"; files use the page name.
FILE_NAMES = {"battery": "hardware"}
VIEWPORT = {"width": 1440, "height": 960}

log = logging.getLogger("screenshots")


def settle(page: Page) -> None:
    """Wait until the page has data and motion has stopped."""
    page.wait_for_load_state("networkidle")
    time.sleep(2.5)


def tab_visible(page: Page, name: str) -> bool:
    """True when the navigation shows a tab for `name`."""
    tab = page.locator(f'#tabs [data-tab="{name}"]').first
    return tab.count() > 0 and tab.is_visible()


def shoot(url: str, name: str, out: Path) -> list[Path]:
    """Capture every page; returns the written files."""
    out.mkdir(parents=True, exist_ok=True)
    written: list[Path] = []
    with sync_playwright() as p:
        browser = p.chromium.launch()
        ctx = browser.new_context(viewport=VIEWPORT, reduced_motion="reduce")
        page = ctx.new_page()
        page.goto(f"{url}/#/command")
        settle(page)
        for tab in PAGES:
            if tab != "command" and not tab_visible(page, tab):
                log.info("skip %s (not shown on this platform)", tab)
                continue
            page.goto(f"{url}/#/{tab}")
            settle(page)
            path = out / f"{name}-{FILE_NAMES.get(tab, tab)}.jpg"
            page.screenshot(path=str(path), type="jpeg", quality=82)
            written.append(path)
            log.info("wrote %s", path)
        page.goto(f"{url}/#/actions")
        settle(page)
        review = page.locator("[data-review]:visible").first
        if review.count() > 0:
            review.click()
            time.sleep(1.0)
            path = out / f"{name}-review.jpg"
            page.screenshot(path=str(path), type="jpeg", quality=82)
            written.append(path)
            log.info("wrote %s", path)
            page.keyboard.press("Escape")
        browser.close()
    return written


def main() -> int:
    """Parse arguments and take the screenshots."""
    logging.basicConfig(level=logging.INFO, format="%(message)s")
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--url", default="http://127.0.0.1:8765")
    ap.add_argument("--name", required=True, help="file prefix, e.g. macos, linux, windows, wsl")
    ap.add_argument("--out", type=Path, default=Path("docs/screenshots"))
    args = ap.parse_args()
    files = shoot(args.url.rstrip("/"), args.name, args.out)
    return 0 if files else 1


if __name__ == "__main__":
    raise SystemExit(main())
