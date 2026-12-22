#!/usr/bin/env python3
"""Stamp copied unsigned OpenLinklan app and extension Info.plists before packaging its IPA."""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
from pathlib import Path
import plistlib
import re


def _compute_version_and_build(base: object, run_number: str, commit: str) -> tuple[str, str]:
    if not isinstance(base, str) or not re.fullmatch(r"[0-9]+\.[0-9]+(?:\.[0-9]+)?", base):
        raise ValueError("app version must be major.minor or major.minor.patch")
    if not re.fullmatch(r"[1-9][0-9]*", run_number):
        raise ValueError("CI run number must be a positive integer")
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise ValueError("source commit must be a full lowercase Git SHA")
    version = ".".join([*base.split(".")[:2], run_number])
    build = datetime.now(timezone.utc).strftime("%Y%m%d%H%M%S")
    return version, build


def stamp(
    path: Path,
    run_number: str,
    commit: str,
    *,
    version: str | None = None,
    build: str | None = None,
    icon_file: str | None = None,
) -> tuple[str, str]:
    info = plistlib.loads(path.read_bytes())
    computed_version, computed_build = _compute_version_and_build(
        info.get("CFBundleShortVersionString"), run_number, commit
    )
    resolved_version = version or computed_version
    resolved_build = build or computed_build
    updated = {
        **info,
        "CFBundleShortVersionString": resolved_version,
        "CFBundleVersion": resolved_build,
        "OpenLinklanSourceCommit": commit,
    }
    if icon_file:
        updated["CFBundleIconFile"] = icon_file
    path.write_bytes(plistlib.dumps(updated))
    bundle_name = info.get("CFBundleName") or info.get("CFBundleDisplayName") or path.parent.name
    print(f"{bundle_name} {resolved_version} ({resolved_build}, {commit[:12]})")
    return resolved_version, resolved_build


def stamp_many(
    paths: list[Path],
    run_number: str,
    commit: str,
    *,
    icon_file: str | None = None,
) -> None:
    if not paths:
        raise ValueError("at least one Info.plist path is required")
    first_info = plistlib.loads(paths[0].read_bytes())
    version, build = _compute_version_and_build(
        first_info.get("CFBundleShortVersionString"), run_number, commit
    )
    for index, plist_path in enumerate(paths):
        stamp(
            plist_path,
            run_number,
            commit,
            version=version,
            build=build,
            icon_file=icon_file if index == 0 else None,
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("plists", nargs="+", type=Path)
    parser.add_argument("--run-number", required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--icon-file", default=None)
    args = parser.parse_args()
    stamp_many(args.plists, args.run_number, args.commit, icon_file=args.icon_file)
