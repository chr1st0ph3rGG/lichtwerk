"""Measure authenticated API latency against tests/scale.sql data."""
import base64
import http.cookiejar
import json
import os
import statistics
import time
import urllib.request

base = os.environ.get("TEST_URL", "http://127.0.0.1:3101")
rows = int(os.environ.get("HARNESS_SCALE_ROWS", "2000000"))
filename_matches = max(0, 1 + (rows - 5671) // 10000)
client = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
credentials = json.dumps({"password": os.environ.get("TEST_PASSWORD", "test-only-gallery-password")}).encode()
login = urllib.request.Request(base + "/api/login", data=credentials, headers={
    "Content-Type": "application/json", "X-Gallery-Request": "1",
})
with client.open(login, timeout=10):
    pass

def media_cursor(media_id):
    """A /api/media page cursor: URL-safe base64 of 'm' plus the media id."""
    return base64.urlsafe_b64encode(f"m{media_id}".encode()).decode().rstrip("=")

for label, query in [
    ("media", ""),
    ("common person", "person=1"),
    ("common tag", "tags=10001"),
    ("two tags", "tags=10001,10002"),
    ("person and two tags", "person=1&tags=10001,10002"),
    ("filename", "q=Photo%205671"),
    ("deep cursor page", f"tags=10001,10002&cursor={media_cursor(min(500000, rows // 4))}"),
]:
    timings = []
    for _ in range(24):
        start = time.perf_counter()
        with client.open(base + "/api/media?" + query, timeout=15) as result:
            page = json.load(result)
        timings.append((time.perf_counter() - start) * 1000)
        if label == "filename" and filename_matches <= 72:
            assert len(page["items"]) == filename_matches and page["next"] is None, label
        else:
            assert len(page["items"]) == 72 and page["next"] is not None, label
    ordered = sorted(timings)
    print(f"{label}: Median {statistics.median(timings):.1f} ms, p95 {ordered[22]:.1f} ms")
