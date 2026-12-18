"""Measure authenticated API latency against tests/scale.sql data."""
import http.cookiejar
import json
import os
import statistics
import time
import urllib.request

base = os.environ.get("TEST_URL", "http://127.0.0.1:3101")
client = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
credentials = json.dumps({"password": os.environ.get("TEST_PASSWORD", "test-only-gallery-password")}).encode()
login = urllib.request.Request(base + "/api/login", data=credentials, headers={
    "Content-Type": "application/json", "X-Gallery-Request": "1",
})
with client.open(login, timeout=10):
    pass

for label, query in [
    ("media", ""),
    ("common model", "model=1"),
    ("common tag", "tags=1"),
    ("two tags", "tags=1,2"),
    ("model and two tags", "model=1&tags=1,2"),
    ("filename", "q=Photo%205671"),
    ("deep cursor page", "tags=1,2&before=500000"),
]:
    timings = []
    for _ in range(24):
        start = time.perf_counter()
        with client.open(base + "/api/media?" + query, timeout=15) as result:
            page = json.load(result)
        timings.append((time.perf_counter() - start) * 1000)
        assert len(page["items"]) == 72 and page["next"] > 0, label
    ordered = sorted(timings)
    print(f"{label}: Median {statistics.median(timings):.1f} ms, p95 {ordered[22]:.1f} ms")
