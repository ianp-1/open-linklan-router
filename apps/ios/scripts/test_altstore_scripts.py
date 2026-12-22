#!/usr/bin/env python3
"""Unit tests for OpenLinklan AltStore IPA versioning and catalog metadata generation."""

from __future__ import annotations

import importlib.util
import json
from pathlib import Path
import plistlib
import struct
import tempfile
import unittest
import zipfile

SCRIPTS_DIR = Path(__file__).resolve().parent


def _load(name: str, filename: str):
    spec = importlib.util.spec_from_file_location(name, SCRIPTS_DIR / filename)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


version_ipa = _load("version_ipa", "version-ipa.py")
altstore_source = _load("altstore_source", "altstore-source.py")


def _make_plist(bundle_id: str, exe: str, *, platform: str = "iPhoneOS") -> bytes:
    return plistlib.dumps(
        {
            "CFBundleIdentifier": bundle_id,
            "CFBundleName": exe,
            "CFBundleExecutable": exe,
            "CFBundleShortVersionString": "1.0.0",
            "CFBundleVersion": "1",
            "CFBundleSupportedPlatforms": [platform],
            "MinimumOSVersion": "27.0",
            "NSLocalNetworkUsageDescription": "Discovers your local LA7-5G router.",
        }
    )


class AltStoreScriptsTests(unittest.TestCase):
    def test_stamp_and_publish_unsigned_ipa_with_widget_extension(self) -> None:
        commit = "a" * 40
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app_plist = root / "app.plist"
            ext_plist = root / "ext.plist"
            app_plist.write_bytes(_make_plist("com.openlinklan.ios", "OpenLinklan"))
            ext_plist.write_bytes(_make_plist("com.openlinklan.ios.widgets", "OpenLinklanWidgets"))

            version_ipa.stamp_many([app_plist, ext_plist], "42", commit, icon_file="AppIcon1024.png")
            app_meta = plistlib.loads(app_plist.read_bytes())
            ext_meta = plistlib.loads(ext_plist.read_bytes())
            self.assertEqual(app_meta["CFBundleShortVersionString"], "1.0.42")
            self.assertEqual(app_meta["CFBundleVersion"], ext_meta["CFBundleVersion"])
            self.assertEqual(app_meta["CFBundleIconFile"], "AppIcon1024.png")
            self.assertNotIn("CFBundleIconFile", ext_meta)
            self.assertEqual(ext_meta["OpenLinklanSourceCommit"], commit)

            ipa_path = root / "OpenLinklan-unsigned.ipa"
            with zipfile.ZipFile(ipa_path, "w") as zf:
                zf.writestr("Payload/OpenLinklan.app/Info.plist", app_plist.read_bytes())
                zf.writestr("Payload/OpenLinklan.app/OpenLinklan", b"macho")
                zf.writestr(
                    "Payload/OpenLinklan.app/PlugIns/OpenLinklanWidgets.appex/Info.plist",
                    ext_plist.read_bytes(),
                )
                zf.writestr(
                    "Payload/OpenLinklan.app/PlugIns/OpenLinklanWidgets.appex/OpenLinklanWidgets",
                    b"macho-ext",
                )

            out_dir = root / "site"
            icon_path = SCRIPTS_DIR / "icon.png"
            altstore_source.publish(
                ipa_path,
                icon_path,
                out_dir,
                "https://repo.example.test",
                release_notes="Fix Tailscale HSTS transport",
            )

            app_json = json.loads((out_dir / "open-linklan/app.json").read_text(encoding="utf-8"))
            self.assertEqual(app_json["bundleIdentifier"], "com.openlinklan.ios")
            self.assertEqual(app_json["iconURL"], "https://repo.example.test/open-linklan/icon.png")
            self.assertNotIn("Live Activities", app_json["localizedDescription"])
            self.assertEqual(
                app_json["appPermissions"]["entitlements"],
                ["com.apple.security.application-groups"],
            )
            self.assertIn("Fix Tailscale HSTS transport", app_json["versions"][0]["localizedDescription"])
            self.assertIn(commit[:12], app_json["versions"][0]["localizedDescription"])
            expected_name = f"OpenLinklan-1.0.42-{app_meta['CFBundleVersion']}-{commit[:12]}.ipa"
            self.assertTrue((out_dir / "open-linklan" / expected_name).is_file())
            self.assertTrue((out_dir / "open-linklan/icon.png").is_file())
            self.assertTrue((out_dir / ".nojekyll").is_file())

    def test_rejects_signed_or_simulator_ipa(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            signed_ipa = root / "signed.ipa"
            with zipfile.ZipFile(signed_ipa, "w") as zf:
                zf.writestr("Payload/OpenLinklan.app/Info.plist", _make_plist("com.openlinklan.ios", "OpenLinklan"))
                zf.writestr("Payload/OpenLinklan.app/OpenLinklan", b"macho")
                zf.writestr("Payload/OpenLinklan.app/_CodeSignature/CodeResources", b"sig")

            with self.assertRaises(ValueError):
                altstore_source.publish(signed_ipa, SCRIPTS_DIR / "icon.png", root / "o1", "https://repo.example.test")

            sim_ipa = root / "sim.ipa"
            with zipfile.ZipFile(sim_ipa, "w") as zf:
                zf.writestr(
                    "Payload/OpenLinklan.app/Info.plist",
                    _make_plist("com.openlinklan.ios", "OpenLinklan", platform="iPhoneSimulator"),
                )
                zf.writestr("Payload/OpenLinklan.app/OpenLinklan", b"macho")

            with self.assertRaises(ValueError):
                altstore_source.publish(sim_ipa, SCRIPTS_DIR / "icon.png", root / "o2", "https://repo.example.test")

    def test_rejects_ipa_missing_widget_extension(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            ipa_path = root / "no-widget.ipa"
            with zipfile.ZipFile(ipa_path, "w") as zf:
                zf.writestr("Payload/OpenLinklan.app/Info.plist", _make_plist("com.openlinklan.ios", "OpenLinklan"))
                zf.writestr("Payload/OpenLinklan.app/OpenLinklan", b"macho")

            with self.assertRaises(ValueError):
                altstore_source.publish(ipa_path, SCRIPTS_DIR / "icon.png", root / "o3", "https://repo.example.test")

    def test_entitlements_plists_declare_app_group(self) -> None:
        ios_root = SCRIPTS_DIR.parent
        for rel in ("Config/OpenLinklan.entitlements", "Config/Widgets.entitlements"):
            data = plistlib.loads((ios_root / rel).read_bytes())
            self.assertEqual(
                data.get("com.apple.security.application-groups"),
                ["group.com.openlinklan.ios"],
            )

    def test_bundled_app_icon_is_valid_1024_opaque_png_and_synced(self) -> None:
        icon_bundle = SCRIPTS_DIR.parent / "App/AppIcon.icon"
        icon_json = json.loads((icon_bundle / "icon.json").read_text(encoding="utf-8"))
        layer_names = [
            layer["image-name"]
            for group in icon_json["groups"]
            for layer in group["layers"]
        ]
        self.assertTrue(layer_names)
        for name in layer_names:
            svg_path = icon_bundle / "Assets" / name
            self.assertTrue(svg_path.is_file(), f"Missing SVG layer: {svg_path}")
            self.assertIn("<svg", svg_path.read_text(encoding="utf-8"))

        script_bytes = (SCRIPTS_DIR / "icon.png").read_bytes()
        self.assertTrue(script_bytes.startswith(b"\x89PNG\r\n\x1a\n"))
        self.assertEqual(script_bytes[12:16], b"IHDR")
        width, height, bit_depth, color_type = struct.unpack(">IIBB", script_bytes[16:26])
        self.assertEqual((width, height, bit_depth, color_type), (1024, 1024, 8, 2))

    def test_stamp_v1_1_0_sorts_above_legacy_1_0_83(self) -> None:
        commit = "b" * 40
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app_plist = root / "app.plist"
            ext_plist = root / "ext.plist"
            app_bytes = _make_plist("com.openlinklan.ios", "OpenLinklan")
            ext_bytes = _make_plist("com.openlinklan.ios.widgets", "OpenLinklanWidgets")
            app_plist.write_bytes(plistlib.dumps({**plistlib.loads(app_bytes), "CFBundleShortVersionString": "1.1.0"}))
            ext_plist.write_bytes(plistlib.dumps({**plistlib.loads(ext_bytes), "CFBundleShortVersionString": "1.1.0"}))

            version_ipa.stamp_many([app_plist, ext_plist], "24", commit, icon_file="AppIcon1024.png")
            app_meta = plistlib.loads(app_plist.read_bytes())
            ext_meta = plistlib.loads(ext_plist.read_bytes())
            self.assertEqual(app_meta["CFBundleShortVersionString"], "1.1.24")
            self.assertEqual(ext_meta["CFBundleShortVersionString"], "1.1.24")
            self.assertGreater(tuple(int(p) for p in app_meta["CFBundleShortVersionString"].split(".")), (1, 0, 83))


if __name__ == "__main__":
    unittest.main()
