"""Resolve both platforms and the source revision from one published manifest."""
import hashlib
from io import BytesIO
import json
import os
import re
import subprocess
from zipfile import ZipFile


IMAGE = "ghcr.io/lichtwerk-gallery/lichtwerk"
ARCHES = ("amd64", "arm64")
REPOSITORY = "lichtwerk-gallery/lichtwerk"
MAX_ARCHIVE = 65536
MAX_METADATA = 1024


def require_digest(value):
    if not isinstance(value, str) or not re.fullmatch(r"sha256:[0-9a-f]{64}", value):
        raise ValueError("Invalid image digest")
    return value


def require_commit(value):
    if not isinstance(value, str) or not re.fullmatch(r"[0-9a-f]{40}", value):
        raise ValueError("Invalid source revision")
    return value


def positive_id(value):
    if not re.fullmatch(r"[1-9][0-9]*", str(value)):
        raise ValueError("Invalid GitHub run or artifact ID")
    return str(value)


def api(path):
    # The token is supplied through GH_TOKEN; no archive is written to disk.
    return subprocess.check_output(["gh", "api", "--hostname", "github.com", path], timeout=30)


def parse_publish_archive(data):
    """Treat the artifact as data only, never extract or run its contents."""
    if len(data) > MAX_ARCHIVE:
        raise ValueError("Publish artifact exceeds archive size limit")
    with ZipFile(BytesIO(data)) as archive:
        entries = archive.infolist()
        if (len(entries) != 1 or entries[0].filename != "published-manifest.json"
                or entries[0].file_size > MAX_METADATA or entries[0].is_dir()):
            raise ValueError("Unexpected publish artifact contents")
        with archive.open(entries[0]) as member:
            content = member.read(MAX_METADATA + 1)
        if len(content) > MAX_METADATA:
            raise ValueError("Publish metadata exceeds size limit")
    metadata = json.loads(content)
    if not isinstance(metadata, dict) or set(metadata) != {"digest", "commit"}:
        raise ValueError("Invalid publish metadata schema")
    return {"digest": require_digest(metadata["digest"]),
            "commit": require_commit(metadata["commit"])}


def fetch_published_metadata(run_id, attempt, get=api):
    run_id = positive_id(run_id)
    attempt = positive_id(attempt)
    name = f"published-manifest-{attempt}"
    base = f"repos/{REPOSITORY}/actions"
    response = json.loads(get(f"{base}/runs/{run_id}/artifacts?name={name}&per_page=100"))
    matches = [artifact for artifact in response["artifacts"]
               if artifact.get("name") == name and artifact.get("expired") is False]
    if len(matches) != 1:
        raise ValueError("Expected one unexpired manifest artifact from Publish")
    artifact = matches[0]
    size = artifact.get("size_in_bytes")
    if type(size) is not int or not 0 < size <= MAX_ARCHIVE:
        raise ValueError("Unexpected Publish artifact size")
    artifact_id = positive_id(artifact["id"])
    data = get(f"{base}/artifacts/{artifact_id}/zip")
    digest = artifact.get("digest")
    if digest and require_digest(digest) != "sha256:" + hashlib.sha256(data).hexdigest():
        raise ValueError("Publish artifact checksum does not match")
    return parse_publish_archive(data)


def inspect(reference, field):
    return json.loads(subprocess.check_output(
        ["docker", "buildx", "imagetools", "inspect", "--format",
         "{{json ." + field + "}}", reference], text=True,
    ))


def resolve(get=inspect, published=None, expected_commit=None):
    if published is not None:
        digest = require_digest(published["digest"])
        commit = require_commit(published["commit"])
        if commit != require_commit(expected_commit):
            raise ValueError("Publish artifact revision does not match workflow run")
        manifest = get(f"{IMAGE}@{digest}", "Manifest")
        if require_digest(manifest["digest"]) != digest:
            raise ValueError("Registry returned a different manifest digest")
    else:
        manifest = get(f"{IMAGE}:latest", "Manifest")
        digest = require_digest(manifest["digest"])
        commit = None

    images = {}
    for arch in ARCHES:
        matches = [item["digest"] for item in manifest["manifests"]
                   if item.get("platform", {}).get("os") == "linux"
                   and item.get("platform", {}).get("architecture") == arch]
        if len(matches) != 1:
            raise ValueError(f"Expected exactly one {arch} image")
        platform_digest = require_digest(matches[0])
        reference = f"{IMAGE}@{platform_digest}"
        config = get(reference, "Image")
        revision = require_commit(config["config"]["Labels"]["org.opencontainers.image.revision"])
        if commit is not None and revision != commit:
            raise ValueError("Platform revision does not match published manifest")
        commit = revision
        images[arch] = reference

    return {"manifest": digest, "commit": commit, **images}


def main():
    published_sha = os.environ.get("PUBLISHED_SHA")
    published = None
    if published_sha:
        published = fetch_published_metadata(os.environ["PUBLISHED_RUN_ID"], os.environ["PUBLISHED_RUN_ATTEMPT"])
    result = resolve(published=published, expected_commit=published_sha)
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        for key, value in result.items():
            print(f"{key}={value}", file=output)
    print(f"Scanning manifest {result['manifest']} from commit {result['commit']}")


if __name__ == "__main__":
    main()
