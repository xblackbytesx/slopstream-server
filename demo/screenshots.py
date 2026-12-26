"""The README's pictures: seeds a fresh server through its website and its own API, takes the
website shots and draws the hero (the website on a laptop, the app on a phone).

    python demo/screenshots.py all     # seed, shots, hero
    python demo/screenshots.py hero    # redraw the hero only

Needs Playwright with Chromium, a fresh server at SLOPSTREAM_URL (default
http://localhost:8080) with the account DEMO_EMAIL / DEMO_PASSWORD made by `make admin` and
`make password`, and the app repo next to this one (APP_DIR, default ../slopstream): its
demo/demo.json and demo/.cache (from `python3 demo/fetch.py` there) and the phone shot from its
`make showcase`. Pictures never leave the cache: requests for them are answered from it.
"""
import json
import os
import sys
import time
import urllib.request
from pathlib import Path

from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent
REPO = HERE.parent
APP = Path(os.environ.get("APP_DIR", REPO.parent / "slopstream")).resolve()
DEMO = APP / "demo"
CACHE = DEMO / ".cache"
SHOTS = REPO / "docs" / "screenshots"
URL = os.environ.get("SLOPSTREAM_URL", "http://localhost:8080").rstrip("/")
EMAIL = os.environ.get("DEMO_EMAIL", "alex@example.com")
PASSWORD = os.environ.get("DEMO_PASSWORD", "demo-password-1")
WIDTH, HEIGHT = 1440, 900
CHROMIUM_ARGS = ["--no-sandbox", "--disable-gpu", "--disable-dev-shm-usage", "--allow-file-access-from-files"]


def channels():
    return json.loads((DEMO / "demo.json").read_text(encoding="utf-8"))


def serve_pictures(route):
    """Thumbnails and channel pictures from the app's demo cache, never the network."""
    url = route.request.url
    picture = None
    if "i.ytimg.com/vi/" in url:
        picture = CACHE / (url.split("/vi/")[1].split("/")[0] + ".jpg")
    else:
        for c in channels():
            if c.get("avatar") and url.startswith(c["avatar"].split("=")[0]):
                picture = CACHE / f"{c['id']}.jpg"
    if picture and picture.exists():
        route.fulfill(status=200, content_type="image/jpeg", body=picture.read_bytes())
    else:
        route.abort()


def sync(token: str, body: dict) -> dict:
    req = urllib.request.Request(
        f"{URL}/api/v1/sync", data=json.dumps(body).encode(), method="POST",
        headers={"Authorization": f"Bearer {token}", "Content-Type": "application/json"},
    )
    with urllib.request.urlopen(req, timeout=30) as r:
        return json.loads(r.read())


def set_device(token: str, body: dict) -> None:
    """What the app does on connecting: tells the server whether this device is a player."""
    req = urllib.request.Request(
        f"{URL}/api/v1/device", data=json.dumps(body).encode(), method="PUT",
        headers={"Authorization": f"Bearer {token}", "Content-Type": "application/json"},
    )
    urllib.request.urlopen(req, timeout=30).close()


def login(page) -> None:
    page.goto(f"{URL}/login")
    page.fill("input[name=email]", EMAIL)
    page.fill("input[name=password]", PASSWORD)
    page.click("button[type=submit]")
    page.wait_for_url(lambda u: "/login" not in u)


def seed(page) -> None:
    login(page)

    page.goto(f"{URL}/settings")
    page.fill("input[name=name]", "Alex")
    page.locator("form[action='/settings/profile'] button[type=submit]").click()
    page.wait_for_load_state("networkidle")

    def token(label: str) -> str:
        page.goto(f"{URL}/devices")
        page.fill("input[name=label]", label)
        page.locator("form[action='/devices/tokens'] button[type=submit]").click()
        return page.locator("#new-token-value").inner_text().strip()

    phone = token("Pixel 10")
    # TVs are players, the phone is not (the app's defaults).
    set_device(phone, {"player": False})
    for tv in ("Living room TV", "Bedroom TV"):
        set_device(token(tv), {"player": True})
    # The living room TV takes videos from the whole house.
    page.goto(f"{URL}/devices")
    page.locator("li", has_text="Living room TV").locator("form[action$='/shared'] button").click()
    page.wait_for_load_state("networkidle")

    now = int(time.time() * 1000)
    cs = channels()
    videos = sorted(
        ((c, v) for c in cs for v in c["videos"]),
        key=lambda cv: cv[1]["published"], reverse=True,
    )
    # Dates as in the app's showcase: the newest upload came out three hours ago.
    newest = max(_ms(v["published"]) for _, v in videos)
    shift = now - 3 * 3_600_000 - newest

    def item(c, v):
        return {
            "source": "yt", "remoteId": v["id"], "title": v["title"], "channelId": c["id"],
            "channelName": c["name"].split(" [")[0], "thumbnailUrl": f"https://i.ytimg.com/vi/{v['id']}/hq720.jpg",
            "kind": "VIDEO",
        }

    subscriptions = [{
        "baseRev": 0, "source": "yt", "remoteId": c["id"], "name": c["name"].split(" [")[0], "avatarUrl": c.get("avatar"),
        "favorite": c["favorite"], "addedAt": now - 90 * 86_400_000, "updatedAt": now - 3_600_000 - i * 1000,
        "deletedAt": None, "deviceId": "demo-pixel",
    } for i, c in enumerate(cs)]
    later = [{
        **item(c, v), "baseRev": 0, "durationSec": v["durationSec"], "publishedAt": _ms(v["published"]) + shift,
        "addedAt": now - (i + 1) * 5_400_000, "updatedAt": now - (i + 1) * 5_400_000, "deletedAt": None, "deviceId": "demo-pixel",
    } for i, (c, v) in enumerate(videos[4:22:3])]
    history = []
    for i, (c, v) in enumerate(videos[:16:2]):
        d = (v["durationSec"] or 600) * 1000
        watched = i in (2, 5, 6)
        history.append({
            **item(c, v), "baseRev": 0, "positionMs": d if watched else d * (2 + i) // 12, "durationMs": d,
            "watched": watched, "updatedAt": now - (i + 1) * 7_200_000, "deletedAt": None, "deviceId": "demo-pixel",
        })
    playlists, playlist_items = [], []
    for n, (key, title, picks) in enumerate([
        ("favorites", None, videos[1:18:3]),
        ("3f0c6a52-0c1e-4a57-9a52-6f1f0d3b7c01", "Build this weekend", videos[2:12:2]),
        ("3f0c6a52-0c1e-4a57-9a52-6f1f0d3b7c02", "Watch with the kids", videos[3:24:7]),
    ]):
        if title:
            at = now - (n + 1) * 86_400_000
            playlists.append({"baseRev": 0, "source": "yt", "remoteId": key, "title": title, "addedAt": at,
                              "updatedAt": at, "deletedAt": None, "deviceId": "demo-pixel"})
        for i, (c, v) in enumerate(picks):
            at = now - (i + 1) * 4_000_000 - n * 1000
            playlist_items.append({
                **item(c, v), "baseRev": 0, "playlistId": key, "durationSec": v["durationSec"],
                "publishedAt": _ms(v["published"]) + shift, "addedAt": at, "updatedAt": at, "deletedAt": None,
                "deviceId": "demo-pixel",
            })
    sync(phone, {"protocol": 1, "playlists": playlists, "playlistItems": playlist_items, "cursor": 0, "clientNow": now, "subscriptions": subscriptions,
                 "watchLater": later, "watchState": history, "sessionFingerprints": {}})


def _ms(iso: str) -> int:
    from datetime import datetime
    return int(datetime.fromisoformat(iso).timestamp() * 1000)


def shots(page) -> None:
    SHOTS.mkdir(parents=True, exist_ok=True)
    for name, path in [("home", "/"), ("subscriptions", "/subscriptions"), ("watch-later", "/watch-later"),
                       ("playlists", "/playlists"),
                       ("history", "/history"), ("devices", "/devices"), ("services", "/services")]:
        shoot(page, path, f"web-{name}.png")


def phone_shots(browser) -> None:
    """The website on a phone: Home, and the menu open over it."""
    ctx = browser.new_context(viewport={"width": 390, "height": 844}, device_scale_factor=3, is_mobile=True,
                              has_touch=True, color_scheme="dark", locale="en-US", timezone_id="Europe/Amsterdam")
    ctx.route("**/*", lambda route: serve_pictures(route) if route.request.resource_type == "image" else route.continue_())
    page = ctx.new_page()
    login(page)
    shoot(page, "/", "web-phone-home.png")
    page.click("button[popovertarget=sidebar]")
    page.wait_for_timeout(400)
    page.screenshot(path=SHOTS / "web-phone-menu.png")
    print(f"wrote {SHOTS / 'web-phone-menu.png'}")
    ctx.close()


def shoot(page, path: str, name: str) -> None:
    page.goto(URL + path)
    page.wait_for_load_state("networkidle")
    page.evaluate("Promise.all([...document.images].map(i => i.decode().catch(() => {})))")
    page.screenshot(path=SHOTS / name)
    print(f"wrote {SHOTS / name}")


def hero() -> None:
    phone = APP / "docs" / "screenshots" / "phone-videos.png"
    if not phone.exists():
        sys.exit(f"no {phone}: run `make showcase` in the app repo first")
    laptop = SHOTS / "web-home.png"
    q = f"?laptop={laptop.as_uri()}&phone={phone.as_uri()}"
    with sync_playwright() as pw:
        browser = pw.chromium.launch(args=CHROMIUM_ARGS)
        page = browser.new_page(viewport={"width": 1600, "height": 1000}, device_scale_factor=1.5)
        page.goto((HERE / "hero.html").as_uri() + q)
        page.evaluate("document.fonts.ready")
        page.wait_for_function("document.body.dataset.ready === 'yes'")
        page.locator("#stage").screenshot(path=SHOTS / "hero.png", omit_background=True)
        browser.close()
    print(f"wrote {SHOTS / 'hero.png'}")


def main() -> None:
    what = sys.argv[1] if len(sys.argv) > 1 else "all"
    if what == "hero":
        return hero()
    with sync_playwright() as pw:
        browser = pw.chromium.launch(args=CHROMIUM_ARGS)
        ctx = browser.new_context(viewport={"width": WIDTH, "height": HEIGHT}, device_scale_factor=2,
                                  color_scheme="dark", locale="en-US", timezone_id="Europe/Amsterdam")
        ctx.route("**/*", lambda route: serve_pictures(route) if route.request.resource_type == "image" else route.continue_())
        page = ctx.new_page()
        seed(page)
        shots(page)
        phone_shots(browser)
        browser.close()
    hero()


if __name__ == "__main__":
    main()
