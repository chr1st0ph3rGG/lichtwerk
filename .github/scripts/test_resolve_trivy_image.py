"""Regression tests for scan attribution and platform manifest consistency."""
import hashlib
from io import BytesIO
import json
import unittest
from zipfile import ZipFile
from resolve_trivy_image import IMAGE, MAX_METADATA, fetch_published_metadata, parse_publish_archive, resolve


MANIFEST = "sha256:" + "a" * 64
AMD = "sha256:" + "b" * 64
ARM = "sha256:" + "c" * 64
COMMIT = "d" * 40


def manifest():
    return {"digest": MANIFEST, "manifests": [
        {"digest": AMD, "platform": {"os": "linux", "architecture": "amd64"}},
        {"digest": ARM, "platform": {"os": "linux", "architecture": "arm64"}},
        {"digest": "sha256:" + "e" * 64, "platform": {"os": "unknown", "architecture": "unknown"}},
    ]}


def config(commit=COMMIT):
    return {"config": {"Labels": {"org.opencontainers.image.revision": commit}}}


def archive(entries):
    data = BytesIO()
    with ZipFile(data, "w") as zipped:
        for name, value in entries:
            zipped.writestr(name, value)
    return data.getvalue()


class ArtifactTests(unittest.TestCase):
    def test_artifact_is_read_in_memory_from_exact_run_attempt(self):
        data = archive([("published-manifest.json", json.dumps({"digest": MANIFEST, "commit": COMMIT}))])
        calls = []
        def get(path):
            calls.append(path)
            if "/runs/123/artifacts?" in path:
                return json.dumps({"artifacts": [
                    {"name": "published-manifest-2", "id": 789, "expired": False,
                     "size_in_bytes": len(data), "digest": "sha256:" + hashlib.sha256(data).hexdigest()}
                ]})
            return data
        self.assertEqual(fetch_published_metadata("123", "2", get), {"digest": MANIFEST, "commit": COMMIT})
        self.assertEqual(calls, [
            "repos/lichtwerk-gallery/lichtwerk/actions/runs/123/artifacts?name=published-manifest-2&per_page=100",
            "repos/lichtwerk-gallery/lichtwerk/actions/artifacts/789/zip",
        ])

    def test_unexpected_paths_extra_entries_and_large_metadata_are_rejected(self):
        metadata = json.dumps({"digest": MANIFEST, "commit": COMMIT})
        for entries in (
            [("../published-manifest.json", metadata)],
            [("published-manifest.json", metadata), ("script.sh", "unexpected")],
            [("published-manifest.json", "x" * (MAX_METADATA + 1))],
        ):
            with self.subTest(entries=entries), self.assertRaises(ValueError):
                parse_publish_archive(archive(entries))

    def test_bad_checksum_and_run_id_are_rejected(self):
        data = archive([("published-manifest.json", json.dumps({"digest": MANIFEST, "commit": COMMIT}))])
        def get(path):
            if "/runs/" in path:
                return json.dumps({"artifacts": [
                    {"name": "published-manifest-2", "id": 789, "expired": False,
                     "size_in_bytes": len(data), "digest": "sha256:" + "f" * 64}
                ]})
            return data
        with self.assertRaises(ValueError):
            fetch_published_metadata("123", "2", get)
        with self.assertRaises(ValueError):
            fetch_published_metadata("../123", "2", lambda _: self.fail("API must not be called"))


class ResolveTests(unittest.TestCase):
    def test_latest_is_resolved_once_and_both_platforms_are_pinned(self):
        calls = []
        def get(ref, field):
            calls.append((ref, field))
            return manifest() if field == "Manifest" else config()
        result = resolve(get)
        self.assertEqual(calls, [(f"{IMAGE}:latest", "Manifest"),
                                 (f"{IMAGE}@{AMD}", "Image"),
                                 (f"{IMAGE}@{ARM}", "Image")])
        self.assertEqual(result["commit"], COMMIT)
        self.assertEqual(result["manifest"], MANIFEST)

    def test_publish_uses_exact_manifest_and_validates_revision(self):
        def get(ref, field):
            if field == "Manifest":
                self.assertEqual(ref, f"{IMAGE}@{MANIFEST}")
                return manifest()
            return config()
        result = resolve(get, {"digest": MANIFEST, "commit": COMMIT}, COMMIT)
        self.assertEqual(result["amd64"], f"{IMAGE}@{AMD}")

    def test_publish_artifact_with_wrong_commit_is_rejected(self):
        with self.assertRaises(ValueError):
            resolve(lambda *_: self.fail("Registry lookup must not run"),
                    {"digest": MANIFEST, "commit": COMMIT}, "f" * 40)

    def test_mixed_platform_revisions_are_rejected(self):
        def get(ref, field):
            if field == "Manifest":
                return manifest()
            return config(COMMIT if ref.endswith(AMD) else "f" * 40)
        with self.assertRaises(ValueError):
            resolve(get)

    def test_missing_and_duplicate_platform_are_rejected(self):
        for entries in (manifest()["manifests"][:1], manifest()["manifests"] + [manifest()["manifests"][0]]):
            with self.assertRaises(ValueError):
                resolve(lambda ref, field: {"digest": MANIFEST, "manifests": entries}
                        if field == "Manifest" else config())


if __name__ == "__main__":
    unittest.main()
