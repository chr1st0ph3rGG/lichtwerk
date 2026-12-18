import http.cookiejar
import json
import os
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

try:
    call("/api/media")
    raise AssertionError("Anonymous API request accepted")
except urllib.error.HTTPError as error:
    assert error.code == 401, error.code
    assert json.load(error)["code"] == "sign_in_required"

call("/api/login", {"password": os.environ.get("TEST_PASSWORD", "test-only-gallery-password")})
call("/api/scan", {})
page = until("/api/media", lambda data: len(data["items"]) == 3)
ids = {item["name"]: item["id"] for item in page["items"]}
assert len(ids) == 3
new_model = call("/api/models", {"name": "Guest model"})
assert new_model["name"] == "Guest model"
options = call("/api/options")
album = options["albums"][0]
first = next(model for model in options["models"] if model["name"] == "Model A")
second = next(model for model in options["models"] if model["name"] == "Model B")
call(f"/api/album/{album['id']}/label", {"model_id": second["id"], "tag": "Shared"})
assert len(call(f"/api/albums?model={second['id']}")["items"]) == 1
call(f"/api/album/{album['id']}/label", {"model_id": new_model["id"]})
assert call(f"/api/media?model={new_model['id']}")["items"] == []
call(f"/api/asset/{ids['direct.jpg']}/label", {"model_id": first["id"]})
first_page = call(f"/api/media?model={first['id']}&limit=1")
second_page = call(f"/api/media?model={first['id']}&limit=1&before={first_page['next']}")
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
    marker = Path(fixture) / ".gallery-source-id"
    temporary = marker.with_suffix(".offline")
    marker.rename(temporary)
    try:
        scan = call("/api/scan", {})
        until("/api/status", lambda data: data.get("id") == scan["id"] and data.get("state") == "failed")
        assert {item["name"]: item["id"] for item in call("/api/media")["items"]} == ids
        status, _ = call(preview_url, raw=True)
        assert status == 200
    finally:
        temporary.rename(marker)
    scan = call("/api/scan", {})
    until("/api/status", lambda data: data.get("id") == scan["id"] and data.get("state") == "done")
    original = Path(fixture) / "Model A" / "direct.jpg"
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

print("Login, NAS hierarchy, album membership, AND filters, cursor, HTTP ranges and idempotent rescan passed")
if fixture:
    print("NAS outage, cached previews, file replacement, preview versioning and retained tags passed")
