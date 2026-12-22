#!/usr/bin/env python3
"""Package an unsigned OpenLinklan IPA (including PlugIns/*.appex) and metadata for AltStore."""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
from urllib.parse import urlsplit
import zipfile


APP_GROUP_ID = "group.com.openlinklan.ios"
REQUIRED_WIDGET_PLIST = "Payload/OpenLinklan.app/PlugIns/OpenLinklanWidgets.appex/Info.plist"
IOS_ROOT = Path(__file__).resolve().parent.parent


def _load_declared_entitlements() -> list[str]:
    entitlement_keys: set[str] = set()
    for rel in ("Config/OpenLinklan.entitlements", "Config/Widgets.entitlements"):
        path = IOS_ROOT / rel
        if not path.is_file():
            continue
        data = plistlib.loads(path.read_bytes())
        groups = data.get("com.apple.security.application-groups")
        if groups != [APP_GROUP_ID]:
            raise ValueError(f"{rel} must declare com.apple.security.application-groups = [{APP_GROUP_ID}]")
        entitlement_keys.update(str(k) for k in data.keys())
    if not entitlement_keys:
        entitlement_keys.add("com.apple.security.application-groups")
    return sorted(entitlement_keys)


def _validate_embedded_bundles(
    archive: zipfile.ZipFile,
    names: set[str],
    expected_version: str,
    expected_build: str,
) -> None:
    if REQUIRED_WIDGET_PLIST not in names:
        raise ValueError("IPA is missing required embedded OpenLinklanWidgets.appex")
    appex_plists = sorted(
        name
        for name in names
        if name.startswith("Payload/OpenLinklan.app/PlugIns/")
        and name.endswith(".appex/Info.plist")
        and name.count("/") == 4
    )
    for plist_name in appex_plists:
        bundle_dir = plist_name[: -len("/Info.plist")]
        ext_info = plistlib.loads(archive.read(plist_name))
        if ext_info.get("CFBundleSupportedPlatforms") != ["iPhoneOS"]:
            raise ValueError(f"App extension {bundle_dir} must contain an iPhoneOS device build")
        if ext_info.get("CFBundleShortVersionString") != expected_version:
            raise ValueError(f"App extension {bundle_dir} CFBundleShortVersionString mismatch")
        if ext_info.get("CFBundleVersion") != expected_build:
            raise ValueError(f"App extension {bundle_dir} CFBundleVersion mismatch")
        ext_exec = ext_info.get("CFBundleExecutable")
        if not isinstance(ext_exec, str) or f"{bundle_dir}/{ext_exec}" not in names:
            raise ValueError(f"App extension {bundle_dir} has no executable")


def publish(
    ipa: Path,
    icon: Path,
    output: Path,
    base_url: str,
    *,
    release_notes: str | None = None,
    developer_name: str | None = None,
) -> None:
    url = urlsplit(base_url)
    if url.scheme != "https" or not url.netloc or url.query or url.fragment or url.username:
        raise ValueError("base URL must be an HTTPS directory URL without credentials/query/fragment")
    with zipfile.ZipFile(ipa) as archive:
        names = set(archive.namelist())
        if any("/_CodeSignature/" in name for name in names):
            raise ValueError("expected an unsigned IPA without _CodeSignature")
        info = plistlib.loads(archive.read("Payload/OpenLinklan.app/Info.plist"))
        if info["CFBundleIdentifier"] != "com.openlinklan.ios":
            raise ValueError("IPA is not OpenLinklan")
        if info.get("CFBundleSupportedPlatforms") != ["iPhoneOS"]:
            raise ValueError("IPA must contain a device build")
        executable = "Payload/OpenLinklan.app/" + info["CFBundleExecutable"]
        if executable not in names:
            raise ValueError("IPA has no app executable")
        version = info["CFBundleShortVersionString"]
        build = info["CFBundleVersion"]
        if not all(
            isinstance(value, str) and value and all(c in "0123456789." for c in value)
            for value in (version, build)
        ):
            raise ValueError("version and build must be numeric dotted strings")
        _validate_embedded_bundles(archive, names, version, build)
    commit = info.get("OpenLinklanSourceCommit")
    if commit is not None and (not isinstance(commit, str) or not re.fullmatch(r"[0-9a-f]{40}", commit)):
        raise ValueError("source commit must be a full lowercase Git SHA")
    suffix = f"-{commit[:12]}" if commit else ""
    filename = f"open-linklan/OpenLinklan-{version}-{build}{suffix}.ipa"
    base_url = base_url.rstrip("/")
    resolved_developer = (
        developer_name
        or os.environ.get("ALTSTORE_DEVELOPER_NAME")
        or "OpenLinklan"
    ).strip()
    source = {
        "name": "OpenLinklan",
        "identifier": "com.openlinklan.ios.source",
        "apps": [
            {
                "name": "OpenLinklan",
                "bundleIdentifier": info["CFBundleIdentifier"],
                "developerName": resolved_developer,
                "localizedDescription": (
                    "iOS 27 companion for LA7-5G router telemetry, eSIM SGP.22 provisioning, "
                    "Tailscale, DoH, and Smart Charging."
                ),
                "iconURL": f"{base_url}/open-linklan/icon.png",
                "category": "utilities",
                "versions": [
                    {
                        "version": version,
                        "buildVersion": build,
                        "date": datetime.now(timezone.utc).isoformat(),
                        "downloadURL": f"{base_url}/{filename}",
                        "size": ipa.stat().st_size,
                        "minOSVersion": info["MinimumOSVersion"],
                    }
                ],
                "appPermissions": {
                    "entitlements": _load_declared_entitlements(),
                    "privacy": {
                        key: value for key, value in info.items() if key.endswith("UsageDescription")
                    },
                },
            }
        ],
        "news": [],
    }
    notes = release_notes.strip() if release_notes else ""
    if commit:
        release = source["apps"][0]["versions"][0]
        release["marketingVersion"] = f"{version} ({build}, {commit[:12]})"
        release["localizedDescription"] = (
            f"{notes} (commit {commit[:12]})" if notes else f"Built from commit {commit}."
        )
    elif notes:
        source["apps"][0]["versions"][0]["localizedDescription"] = notes
    (output / "open-linklan").mkdir(parents=True, exist_ok=True)
    shutil.copyfile(ipa, output / filename)
    shutil.copyfile(icon, output / "open-linklan/icon.png")
    (output / "open-linklan/app.json").write_text(
        json.dumps(source["apps"][0], indent=2) + "\n", encoding="utf-8"
    )
    (output / ".nojekyll").touch()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ipa", type=Path)
    parser.add_argument("--base-url", required=True)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument(
        "--icon",
        type=Path,
        default=Path(__file__).resolve().parent / "icon.png",
    )
    parser.add_argument("--release-notes", default=None)
    parser.add_argument("--developer-name", default=None)
    args = parser.parse_args()
    publish(
        args.ipa,
        args.icon,
        args.output,
        args.base_url,
        release_notes=args.release_notes,
        developer_name=args.developer_name,
    )
