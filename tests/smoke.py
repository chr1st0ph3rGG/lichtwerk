import http.cookiejar
import json
import os
import shutil
from pathlib import Path
import time
import urllib.error
import urllib.request

base = os.environ.get("TEST_URL", "http://localhost:3000")
client = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))

def call(path, body=None, headers=None, raw=False):
    request = urllib.request.Request(base + path, headers=headers or {})
    if body is not None:
        request.add_header("Content-Type", "application/json")
        request.add_header("X-Gallery-Request", "1")
        request.data = json.dumps(body).encode()
    with client.open(request, timeout=5) as response:
        return (response.status, response.read()) if raw else json.load(response)

def until(path, predicate):
    for _ in range(120):
        result = call(path)
        if predicate(result):
            return result
        time.sleep(0.5)
    raise AssertionError(f"Timed out waiting for {path}")

with client.open(base + "/health", timeout=5) as response:
    assert response.status == 204
    headers = response.headers
    assert "default-src 'self'" in headers["Content-Security-Policy"]
    assert "frame-ancestors 'none'" in headers["Content-Security-Policy"]
    assert headers["X-Content-Type-Options"] == "nosniff"
    assert headers["X-Frame-Options"] == "DENY"
    assert headers["Referrer-Policy"] == "no-referrer"
    assert "camera=()" in headers["Permissions-Policy"]
    assert headers["Cross-Origin-Opener-Policy"] == "same-origin"
    assert "Strict-Transport-Security" not in headers

try:
    call("/api/media")
    raise AssertionError("Anonymous API request accepted")
except urllib.error.HTTPError as error:
    assert error.code == 401, error.code
    assert json.load(error)["code"] == "sign_in_required"

call("/api/login", {"password": os.environ.get("TEST_PASSWORD", "test-only-gallery-password")})
assert call("/api/status")["setup_complete"] is False
try:
    call("/api/scan", {})
    raise AssertionError("Scan accepted before initial setup")
except urllib.error.HTTPError as error:
    assert error.code == 409, error.code
assert call("/api/setup", {})["setup_complete"] is True
page = until("/api/media", lambda data: len(data["items"]) == 3)
ids = {item["name"]: item["id"] for item in page["items"]}
assert len(ids) == 3
new_person = call("/api/people", {"name": "Guest person"})
assert new_person["name"] == "Guest person"
options = call("/api/options")
album = options["albums"][0]
album_asset = f"/api/asset/{ids['album.jpg']}/label"
album_labels = call(album_asset)["tags"]
assert any(tag["id"] == album["id"] and tag["namespace"] == "album" and tag["imported"] for tag in album_labels)
bulk = "/api/media/labels"
batch_tag = call("/api/tags", {"name": "Batch existing"})["id"]
batch = {
    "media_ids": [ids["direct.jpg"], ids["album.jpg"], ids["album.jpg"]],
    "tag_ids": [batch_tag, batch_tag],
    "new_tag": "workflow::Batch review",
}
assert call(bulk, batch)["changed"] == 4
assert call(bulk, batch)["changed"] == 0
created = call("/api/options?q=Batch%20review")["tags"][0]
assert created["namespace"] == "workflow"
assert call(bulk, {"media_ids": list(ids.values()), "tag_ids": [batch_tag, created["id"], album["id"]],
                   "remove": True})["changed"] == 5
assert all(tag["id"] != album["id"] for tag in call(album_asset)["tags"])
scan = call("/api/scan", {})
until("/api/status", lambda data: data.get("id") == scan["id"] and data.get("state") == "done")
assert all(tag["id"] != album["id"] for tag in call(album_asset)["tags"])
# Restore the album assignment for the remaining smoke and browser checks.
site = call("/api/tags", {"name": "site::Studio site"})
assert site["namespace"] == "site"
call(f"/api/album/{album['id']}/label", {"tag_id": site["id"]})
call(bulk, {"media_ids": [ids["album.jpg"]], "tag_ids": [site["id"], album["id"]]})
empty_site = call("/api/tags", {"name": "site::Empty site"})
assert empty_site["namespace"] == "site"
sites = {entry["name"]: entry for entry in call("/api/sites")["items"]}
assert sites["Studio site"]["album_count"] == 1
assert sites["Empty site"]["album_count"] == 0
try:
    call(bulk, {"media_ids": [ids["direct.jpg"], -1], "new_tag": "Atomic error check"})
    raise AssertionError("Batch accepted an unknown media ID")
except urllib.error.HTTPError as error:
    assert error.code == 404
assert call("/api/options?q=Atomic%20error%20check")["tags"] == []
print("Verified atomic bulk tagging, deduplication, retry safety and imported assignments")
first = next(person for person in options["people"] if person["name"] == "Person A")
second = next(person for person in options["people"] if person["name"] == "Person B")
call(f"/api/album/{album['id']}/label", {"person_id": second["id"], "tag": "Shared"})
person_albums = call(f"/api/albums?person={second['id']}")["items"]
assert [entry["id"] for entry in person_albums if entry["video"] is None] == [album["id"]]
assert [entry["video"]["name"] for entry in person_albums if entry["video"]] == ["clip.mp4"]
call(f"/api/album/{album['id']}/label", {"person_id": new_person["id"]})
assert call(f"/api/media?person={new_person['id']}")["items"] == []
call(f"/api/asset/{ids['direct.jpg']}/label", {"person_id": first["id"]})
first_page = call(f"/api/media?person={first['id']}&limit=1")
second_page = call(f"/api/media?person={first['id']}&limit=1&cursor={first_page['next']}")
assert {first_page["items"][0]["id"], second_page["items"][0]["id"]} == {ids["album.jpg"], ids["direct.jpg"]}
assert second_page["next"] is None
call(f"/api/asset/{ids['direct.jpg']}/label", {"tag": "Favorite"})
call(f"/api/asset/{ids['direct.jpg']}/label", {"tag": "Studio"})
tags = {tag["name"]: str(tag["id"]) for tag in call("/api/options")["tags"]}
filtered = call("/api/media?tags=" + ",".join([tags["Favorite"], tags["Studio"]]))
assert [item["id"] for item in filtered["items"]] == [ids["direct.jpg"]]
status, data = call(f"/api/original/{ids['direct.jpg']}", headers={"Range": "bytes=0-9"}, raw=True)
assert status == 206 and len(data) == 10
scan = call("/api/scan", {})
until("/api/status", lambda data: data.get("id") == scan["id"] and data.get("state") == "done")
assert {item["name"]: item["id"] for item in call("/api/media")["items"]} == ids

if fixture := os.environ.get("TEST_FIXTURE"):
    preview = next(item for item in page["items"] if item["name"] == "direct.jpg")
    preview_url = f"/api/preview/{preview['id']}/{preview['version']}/grid"
    for _ in range(120):
        if call(preview_url, raw=True)[0] == 200:
            break
        time.sleep(0.5)
    else:
        raise AssertionError("Thumbnail was not generated")
    source = Path(fixture)
    temporary = source.with_name(source.name + ".offline")
    assert not temporary.exists()
    source.rename(temporary)
    source.mkdir()
    try:
        scan = call("/api/scan", {})
        until("/api/status", lambda data: data.get("id") == scan["id"] and data.get("state") == "failed")
        assert {item["name"]: item["id"] for item in call("/api/media")["items"]} == ids
        status, _ = call(preview_url, raw=True)
        assert status == 200
    finally:
        source.rmdir()
        temporary.rename(source)
    scan = call("/api/scan", {})
    until("/api/status", lambda data: data.get("id") == scan["id"] and data.get("state") == "done")
    original = Path(fixture) / "Person A" / "direct.jpg"
    previous = original.stat()
    os.utime(original, ns=(previous.st_atime_ns, previous.st_mtime_ns + 1_000_000_000))
    scan = call("/api/scan", {})
    until("/api/status", lambda data: data.get("id") == scan["id"] and data.get("state") == "done")
    entry = next(item for item in call("/api/media")["items"] if item["id"] == preview["id"])
    assert entry["version"] == preview["version"] + 1
    assert tags["Studio"] in {str(tag["id"]) for tag in call(f"/api/asset/{entry['id']}/label")["tags"]}
    try:
        call(f"/api/preview/{preview['id']}/{preview['version']}/grid")
        raise AssertionError("Outdated preview version was served")
    except urllib.error.HTTPError as error:
        assert error.code == 404


    for name in ("10.jpg", "2.jpg", "001.jpg"):
        shutil.copyfile(original, original.parent / "Studio" / name)
    duplicate_album = Path(fixture) / "Person B" / "Studio"
    duplicate_album.mkdir(exist_ok=True)
    shutil.copyfile(original, duplicate_album / "001.jpg")
    scan = call("/api/scan", {})
    until("/api/status", lambda data: data.get("id") == scan["id"] and data.get("state") == "done")
    # New paths without a Lua Site are correctly imported as standalone.
    # Explicitly move these three new photos into the existing scoped album.
    unscoped = next(entry for entry in call("/api/albums")["items"]
                    if entry["source_path"] == "Person A/Studio" and entry["site_id"] is None)
    new_photos = [item["id"] for item in call(f"/api/media?gallery={unscoped['id']}")["items"]]
    call(bulk, {"media_ids": new_photos, "tag_ids": [unscoped["id"]], "remove": True})
    call(bulk, {"media_ids": new_photos, "tag_ids": [site["id"], album["id"]]})
    studio_albums = [entry for entry in call("/api/albums")["items"] if entry["name"] == "Studio"]
    assert {entry["source_path"] for entry in studio_albums} == {"Person A/Studio", "Person B/Studio"}
    assert len({entry["id"] for entry in studio_albums}) == 2
    site_album = f"gallery={album['id']}&site={site['id']}"
    first = call(f"/api/media?{site_album}&limit=2")
    second = call(f"/api/media?{site_album}&limit=2&cursor={first['next']}")
    assert [item["name"] for item in first["items"] + second["items"]] == [
        "001.jpg", "2.jpg", "10.jpg", "album.jpg"
    ]
    numbered = {item["name"]: item["id"] for item in first["items"] + second["items"]}
    theme = call("/api/tags", {"name": "theme::Library review"})
    assert theme["namespace"] == "theme" and theme["name"] == "Library review"
    tag_path = f"/api/tags/{theme['id']}"
    assert call(tag_path, {"description": "Notes for this collection"})["description"] == "Notes for this collection"
    cover_path = tag_path + "/cover"
    cover_request = urllib.request.Request(base + cover_path, data=original.read_bytes(), headers={
        "Content-Type": "image/jpeg", "X-Gallery-Request": "1",
    })
    with client.open(cover_request, timeout=5) as response:
        assert json.load(response)["saved"]
    status, custom_cover = call(cover_path, raw=True)
    assert status == 200 and custom_cover == original.read_bytes()
    call(cover_path + "/reset", {})
    try:
        call(cover_path, raw=True)
        raise AssertionError("Empty tag returned a cover after reset")
    except urllib.error.HTTPError as error:
        assert error.code == 404
    for name in ("10.jpg", "2.jpg"):
        call(f"/api/asset/{numbered[name]}/label", {"tag_id": theme["id"]})
    filtered = call(f"/api/media?{site_album}&tags={theme['id']}")
    assert [item["name"] for item in filtered["items"]] == ["2.jpg", "10.jpg"]
    for _ in range(120):
        status, automatic_cover = call(cover_path, raw=True)
        if status == 200:
            break
        time.sleep(0.5)
    else:
        raise AssertionError("Automatic tag cover was not generated")
    assert call(cover_path, raw=True) == (200, automatic_cover)
    call(f"/api/sites/{site['id']}/albums/{album['id']}/order", {"media_id": numbered["10.jpg"], "direction": -1})
    ordered = call(f"/api/media?{site_album}&limit=2")
    assert [item["name"] for item in ordered["items"]] == ["001.jpg", "10.jpg"]
    next_ordered = call(f"/api/media?{site_album}&limit=2&cursor={ordered['next']}")
    assert [item["name"] for item in next_ordered["items"]] == ["2.jpg", "album.jpg"]
    call(f"/api/sites/{site['id']}/albums/{album['id']}/order", {})
    assert [item["name"] for item in call(f"/api/media?{site_album}")["items"]] == [
        "001.jpg", "2.jpg", "10.jpg", "album.jpg"
    ]
    assert call(tag_path, {"description": ""})["description"] is None
    call(tag_path, {"description": "Notes for this collection"})
    print("Verified tag descriptions, uploaded and automatic thumbnails, and filename and manual order")
    warm_item = next(item for item in call(f"/api/media?{site_album}")["items"] if item["name"] == "2.jpg")
    call(f"/api/sites/{site['id']}/albums/{album['id']}/previews", {})
    for _ in range(120):
        status, _ = call(f"/api/preview/{warm_item['id']}/{warm_item['version']}/large", raw=True)
        if status == 200:
            break
        time.sleep(0.5)
    else:
        raise AssertionError("Album large preview was not generated in the background")
    print("Verified album large previews are prepared in the background")

print("Login, Library hierarchy, album membership, AND filters, cursor, HTTP ranges and idempotent rescan passed")
if fixture:
    print("Source outage, cached previews, file replacement, preview versioning and retained tags passed")
