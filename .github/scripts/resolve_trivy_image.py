"""Resolve both platforms and the source revision from one published manifest."""
import json
import os
from pathlib import Path
import re
import subprocess


IMAGE = "ghcr.io/lichtwerk-gallery/lichtwerk"
ARCHES = ("amd64", "arm64")


def require_digest(value):
    if not isinstance(value, str) or not re.fullmatch(r"sha256:[0-9a-f]{64}", value):
        raise ValueError("Invalid image digest")
    return value


def require_commit(value):
    if not isinstance(value, str) or not re.fullmatch(r"[0-9a-f]{40}", value):
        raise ValueError("Invalid source revision")
    return value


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
        published = json.loads(Path(os.environ["PUBLISHED_METADATA"]).read_text())
    result = resolve(published=published, expected_commit=published_sha)
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        for key, value in result.items():
            print(f"{key}={value}", file=output)
    print(f"Scanning manifest {result['manifest']} from commit {result['commit']}")


if __name__ == "__main__":
    main()
