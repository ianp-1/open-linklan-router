#!/usr/bin/env python3
"""Extract clean-room JVM member signatures from Android framework JARs (DEX-backed).

Emits strictly class metadata (binary name, superclass, interfaces, access flags)
and member descriptors (name, JVM type descriptor, access flags, kind). No bytecode,
no method bodies, no string tables, no field values, and no OEM binaries are emitted.
"""

from __future__ import annotations

import argparse
import json
import os
import struct
import sys
import zipfile
from pathlib import Path
from typing import Dict, Iterable, List, Optional, Sequence, Set, Tuple

SCHEMA_VERSION = 1

DEFAULT_FRAMEWORK_DIR = Path(
    os.environ.get(
        "OPEN_LINKLAN_FRAMEWORK_DIR",
        str(Path.home() / ".cache/open-linklan/oem-private/framework"),
    )
)
DEFAULT_OUT = (
    Path(__file__).resolve().parent.parent / "tests" / "oem-framework-signatures.json"
)

# Classes referenced reflectively (or as reflective receivers/fallbacks) by
# apps/api/boot-stub/src/ and apps/lcd/src/, plus their direct Android superclasses
# needed for inherited getMethod()/getField() resolution.
DEFAULT_TARGET_CLASSES: Tuple[str, ...] = (
    # BootReceiver.java
    "android.os.ServiceManager",
    "android.os.SystemProperties",
    # ControlReceiver.java
    "android.net.TetheringManager",
    "android.net.TetheringManager$StartTetheringCallback",
    "android.net.TetheringManager$TetheringRequest",
    "android.net.TetheringManager$TetheringRequest$Builder",
    "android.net.wifi.SoftApConfiguration",
    "android.net.wifi.SoftApConfiguration$Builder",
    "android.net.wifi.WifiManager",
    "android.telephony.SubscriptionInfo",
    "android.telephony.SubscriptionManager",
    "android.telephony.TelephonyManager",
    # WanBridge.java
    "android.net.CaptivePortalData",
    "android.net.EthernetManager",
    "android.net.IpConfiguration",
    "android.net.IpConfiguration$IpAssignment",
    "android.net.IpConfiguration$ProxySettings",
    "android.net.LinkAddress",
    "android.net.LinkProperties",
    "android.net.StaticIpConfiguration",
    "android.net.wifi.WifiConfiguration",
    "android.net.wifi.WifiConfiguration$KeyMgmt",
    "android.net.wifi.WifiManager$ActionListener",
    # LcdActivity.java
    "android.os.PowerManager",
    # Referenced constants/superclasses for completeness
    "android.os.Build$VERSION",
)

# Android DEX access flag bits (class / field / method).
CLASS_FLAG_BITS: Tuple[Tuple[int, str], ...] = (
    (0x0001, "public"),
    (0x0010, "final"),
    (0x0200, "interface"),
    (0x0400, "abstract"),
    (0x1000, "synthetic"),
    (0x2000, "annotation"),
    (0x4000, "enum"),
)

FIELD_FLAG_BITS: Tuple[Tuple[int, str], ...] = (
    (0x0001, "public"),
    (0x0002, "private"),
    (0x0004, "protected"),
    (0x0008, "static"),
    (0x0010, "final"),
    (0x0040, "volatile"),
    (0x0080, "transient"),
    (0x1000, "synthetic"),
    (0x4000, "enum"),
)

METHOD_FLAG_BITS: Tuple[Tuple[int, str], ...] = (
    (0x0001, "public"),
    (0x0002, "private"),
    (0x0004, "protected"),
    (0x0008, "static"),
    (0x0010, "final"),
    (0x0020, "synchronized"),
    (0x0040, "bridge"),
    (0x0080, "varargs"),
    (0x0100, "native"),
    (0x0400, "abstract"),
    (0x0800, "strict"),
    (0x1000, "synthetic"),
    (0x10000, "constructor"),
    (0x20000, "declared_synchronized"),
)

SUPPORTED_DEX_MAGICS = {
    b"dex\n035\x00",
    b"dex\n037\x00",
    b"dex\n038\x00",
    b"dex\n039\x00",
    b"dex\n040\x00",
}


def decode_flags(raw: int, table: Sequence[Tuple[int, str]]) -> List[str]:
    return [name for bit, name in table if (raw & bit) != 0]


def descriptor_to_binary_name(desc: str) -> str:
    if desc.startswith("L") and desc.endswith(";"):
        return desc[1:-1].replace("/", ".")
    return desc


def read_uleb128(data: bytes, offset: int) -> Tuple[int, int]:
    result = 0
    shift = 0
    while True:
        byte = data[offset]
        offset += 1
        result |= (byte & 0x7F) << shift
        if (byte & 0x80) == 0:
            return result, offset
        shift += 7
        if shift > 35:
            raise ValueError(f"invalid uleb128 at offset {offset}")


def read_mutf8_string(data: bytes, str_data_off: int) -> str:
    _, pos = read_uleb128(data, str_data_off)
    end = data.find(b"\x00", pos)
    if end < 0:
        raise ValueError(f"unterminated string at offset {str_data_off}")
    return data[pos:end].decode("utf-8", errors="replace")


class DexReader:
    """Minimal, read-only Android DEX metadata reader (stdlib only)."""

    def __init__(self, data: bytes) -> None:
        if len(data) < 0x70 or data[:8] not in SUPPORTED_DEX_MAGICS:
            raise ValueError(f"unsupported or truncated DEX header: {data[:8]!r}")
        self.data = data
        self.dex_version = data[4:7].decode("ascii")
        endian_tag = struct.unpack_from("<I", data, 0x28)[0]
        if endian_tag != 0x12345678:
            raise ValueError(f"unsupported DEX endian tag: {endian_tag:#x}")

        (
            self.string_ids_size,
            self.string_ids_off,
            self.type_ids_size,
            self.type_ids_off,
            self.proto_ids_size,
            self.proto_ids_off,
            self.field_ids_size,
            self.field_ids_off,
            self.method_ids_size,
            self.method_ids_off,
            self.class_defs_size,
            self.class_defs_off,
        ) = struct.unpack_from("<12I", data, 0x38)

        self._str_cache: Dict[int, str] = {}
        self._type_cache: Dict[int, str] = {}

    def get_string(self, idx: int) -> str:
        cached = self._str_cache.get(idx)
        if cached is not None:
            return cached
        if idx < 0 or idx >= self.string_ids_size:
            raise IndexError(f"string index out of range: {idx}")
        str_data_off = struct.unpack_from("<I", self.data, self.string_ids_off + idx * 4)[0]
        val = read_mutf8_string(self.data, str_data_off)
        self._str_cache[idx] = val
        return val

    def get_type(self, idx: int) -> str:
        cached = self._type_cache.get(idx)
        if cached is not None:
            return cached
        if idx < 0 or idx >= self.type_ids_size:
            raise IndexError(f"type index out of range: {idx}")
        desc_idx = struct.unpack_from("<I", self.data, self.type_ids_off + idx * 4)[0]
        val = self.get_string(desc_idx)
        self._type_cache[idx] = val
        return val

    def get_proto_descriptor(self, proto_idx: int) -> str:
        if proto_idx < 0 or proto_idx >= self.proto_ids_size:
            raise IndexError(f"proto index out of range: {proto_idx}")
        _, return_type_idx, parameters_off = struct.unpack_from(
            "<III", self.data, self.proto_ids_off + proto_idx * 12
        )
        params: List[str] = []
        if parameters_off != 0:
            size = struct.unpack_from("<I", self.data, parameters_off)[0]
            for i in range(size):
                type_idx = struct.unpack_from("<H", self.data, parameters_off + 4 + i * 2)[0]
                params.append(self.get_type(type_idx))
        ret = self.get_type(return_type_idx)
        return f"({''.join(params)}){ret}"

    def get_field(self, field_idx: int) -> Tuple[str, str]:
        _, type_idx, name_idx = struct.unpack_from(
            "<HHI", self.data, self.field_ids_off + field_idx * 8
        )
        return self.get_string(name_idx), self.get_type(type_idx)

    def get_method(self, method_idx: int) -> Tuple[str, str]:
        _, proto_idx, name_idx = struct.unpack_from(
            "<HHI", self.data, self.method_ids_off + method_idx * 8
        )
        return self.get_string(name_idx), self.get_proto_descriptor(proto_idx)

    def get_interfaces(self, interfaces_off: int) -> List[str]:
        if interfaces_off == 0:
            return []
        size = struct.unpack_from("<I", self.data, interfaces_off)[0]
        out: List[str] = []
        for i in range(size):
            type_idx = struct.unpack_from("<H", self.data, interfaces_off + 4 + i * 2)[0]
            out.append(descriptor_to_binary_name(self.get_type(type_idx)))
        return out

    def extract_classes(
        self, targets: Set[str], source_jar: str, dex_entry: str
    ) -> Dict[str, dict]:
        found: Dict[str, dict] = {}
        NO_INDEX = 0xFFFFFFFF
        for i in range(self.class_defs_size):
            (
                class_idx,
                access_flags,
                superclass_idx,
                interfaces_off,
                _source_file_idx,
                _annotations_off,
                class_data_off,
                _static_values_off,
            ) = struct.unpack_from("<8I", self.data, self.class_defs_off + i * 32)
            class_desc = self.get_type(class_idx)
            binary_name = descriptor_to_binary_name(class_desc)
            if binary_name not in targets:
                continue

            superclass = (
                descriptor_to_binary_name(self.get_type(superclass_idx))
                if superclass_idx != NO_INDEX
                else None
            )
            interfaces = self.get_interfaces(interfaces_off)
            fields: List[dict] = []
            methods: List[dict] = []

            if class_data_off != 0:
                pos = class_data_off
                n_static_fields, pos = read_uleb128(self.data, pos)
                n_instance_fields, pos = read_uleb128(self.data, pos)
                n_direct_methods, pos = read_uleb128(self.data, pos)
                n_virtual_methods, pos = read_uleb128(self.data, pos)

                field_idx = 0
                for _ in range(n_static_fields):
                    diff, pos = read_uleb128(self.data, pos)
                    flags, pos = read_uleb128(self.data, pos)
                    field_idx += diff
                    name, desc = self.get_field(field_idx)
                    fields.append(
                        {
                            "name": name,
                            "descriptor": desc,
                            "access_flags": decode_flags(flags, FIELD_FLAG_BITS),
                            "kind": "static",
                        }
                    )

                field_idx = 0
                for _ in range(n_instance_fields):
                    diff, pos = read_uleb128(self.data, pos)
                    flags, pos = read_uleb128(self.data, pos)
                    field_idx += diff
                    name, desc = self.get_field(field_idx)
                    fields.append(
                        {
                            "name": name,
                            "descriptor": desc,
                            "access_flags": decode_flags(flags, FIELD_FLAG_BITS),
                            "kind": "instance",
                        }
                    )

                method_idx = 0
                for _ in range(n_direct_methods):
                    diff, pos = read_uleb128(self.data, pos)
                    flags, pos = read_uleb128(self.data, pos)
                    _code_off, pos = read_uleb128(self.data, pos)
                    method_idx += diff
                    name, desc = self.get_method(method_idx)
                    methods.append(
                        {
                            "name": name,
                            "descriptor": desc,
                            "access_flags": decode_flags(flags, METHOD_FLAG_BITS),
                            "kind": "direct",
                        }
                    )

                method_idx = 0
                for _ in range(n_virtual_methods):
                    diff, pos = read_uleb128(self.data, pos)
                    flags, pos = read_uleb128(self.data, pos)
                    _code_off, pos = read_uleb128(self.data, pos)
                    method_idx += diff
                    name, desc = self.get_method(method_idx)
                    methods.append(
                        {
                            "name": name,
                            "descriptor": desc,
                            "access_flags": decode_flags(flags, METHOD_FLAG_BITS),
                            "kind": "virtual",
                        }
                    )

            fields.sort(key=lambda item: (item["name"], item["descriptor"], item["kind"]))
            methods.sort(key=lambda item: (item["name"], item["descriptor"], item["kind"]))

            found[binary_name] = {
                "source_jar": source_jar,
                "dex_entry": dex_entry,
                "dex_version": self.dex_version,
                "access_flags": decode_flags(access_flags, CLASS_FLAG_BITS),
                "superclass": superclass,
                "interfaces": sorted(interfaces),
                "fields": fields,
                "methods": methods,
            }
        return found


def load_target_classes(args: argparse.Namespace) -> List[str]:
    names: Set[str] = set(DEFAULT_TARGET_CLASSES)
    if args.classes:
        for item in args.classes.split(","):
            stripped = item.strip()
            if stripped:
                names.add(stripped)
    if args.classes_file:
        for line in Path(args.classes_file).read_text(encoding="utf-8").splitlines():
            stripped = line.strip()
            if stripped and not stripped.startswith("#"):
                names.add(stripped)
    return sorted(names)


def extract_manifest(framework_dir: Path, targets: Iterable[str]) -> dict:
    if not framework_dir.is_dir():
        raise FileNotFoundError(f"framework directory not found: {framework_dir}")

    jar_paths = sorted(framework_dir.glob("*.jar"))
    if not jar_paths:
        raise FileNotFoundError(f"no .jar files found in {framework_dir}")

    remaining: Set[str] = set(targets)
    all_targets: Set[str] = set(targets)
    classes: Dict[str, dict] = {}
    source_jars: List[dict] = []

    for jar_path in jar_paths:
        matched_in_jar = 0
        dex_entries: List[str] = []
        with zipfile.ZipFile(jar_path, "r") as zf:
            names = sorted(zf.namelist())
            dex_names = [n for n in names if n.endswith(".dex")]
            if not dex_names:
                class_entries = [n for n in names if n.endswith(".class")]
                if class_entries:
                    raise RuntimeError(
                        f"{jar_path.name} contains JVM .class files ({len(class_entries)}), "
                        "which are not supported by this DEX extractor"
                    )
                continue
            for dex_name in dex_names:
                dex_entries.append(dex_name)
                dex_bytes = zf.read(dex_name)
                reader = DexReader(dex_bytes)
                extracted = reader.extract_classes(all_targets, jar_path.name, dex_name)
                for cls_name, info in extracted.items():
                    if cls_name in classes:
                        print(
                            f"warning: duplicate class {cls_name} in {jar_path.name}!{dex_name} "
                            f"(keeping {classes[cls_name]['source_jar']}!{classes[cls_name]['dex_entry']})",
                            file=sys.stderr,
                        )
                        continue
                    classes[cls_name] = info
                    remaining.discard(cls_name)
                    matched_in_jar += 1
        source_jars.append(
            {
                "jar": jar_path.name,
                "dex_entries": dex_entries,
                "classes_extracted": matched_in_jar,
            }
        )

    # Follow superclasses/interfaces within the same JAR set if any were missed.
    ordered_classes = {k: classes[k] for k in sorted(classes)}
    return {
        "schema_version": SCHEMA_VERSION,
        "format": "open-linklan-oem-framework-signatures",
        "clean_room_notice": (
            "Descriptor-only metadata (class names, superclasses, interfaces, access flags, "
            "and field/method JVM type descriptors). Contains zero bytecode, method bodies, "
            "string literals, field values, or OEM binaries."
        ),
        "source_jars": source_jars,
        "missing_classes": sorted(remaining),
        "classes": ordered_classes,
    }


def format_manifest_json(manifest: dict) -> str:
    """Format deterministically with one compact line per field/method descriptor."""
    lines: List[str] = ["{"]
    top_items = list(manifest.items())
    for t_idx, (t_key, t_val) in enumerate(top_items):
        t_comma = "," if t_idx + 1 < len(top_items) else ""
        if t_key == "classes":
            lines.append('  "classes": {')
            cls_items = list(t_val.items())
            for c_idx, (c_name, c_info) in enumerate(cls_items):
                c_comma = "," if c_idx + 1 < len(cls_items) else ""
                lines.append(f"    {json.dumps(c_name)}: {{")
                meta_keys = [
                    "source_jar",
                    "dex_entry",
                    "dex_version",
                    "access_flags",
                    "superclass",
                    "interfaces",
                ]
                for mk in meta_keys:
                    lines.append(f"      {json.dumps(mk)}: {json.dumps(c_info[mk])},")
                for arr_key, comma_after in (("fields", ","), ("methods", "")):
                    entries = c_info[arr_key]
                    if not entries:
                        lines.append(f"      {json.dumps(arr_key)}: []{comma_after}")
                    else:
                        lines.append(f"      {json.dumps(arr_key)}: [")
                        for e_idx, entry in enumerate(entries):
                            e_comma = "," if e_idx + 1 < len(entries) else ""
                            lines.append(
                                f"        {json.dumps(entry, separators=(',', ':'))}{e_comma}"
                            )
                        lines.append(f"      ]{comma_after}")
                lines.append(f"    }}{c_comma}")
            lines.append(f"  }}{t_comma}")
        elif t_key == "source_jars":
            lines.append('  "source_jars": [')
            for s_idx, sj in enumerate(t_val):
                s_comma = "," if s_idx + 1 < len(t_val) else ""
                lines.append(f"    {json.dumps(sj, separators=(',', ':'))}{s_comma}")
            lines.append(f"  ]{t_comma}")
        else:
            lines.append(f"  {json.dumps(t_key)}: {json.dumps(t_val)}{t_comma}")
    lines.append("}")
    return "\n".join(lines) + "\n"


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--framework-dir",
        type=Path,
        default=DEFAULT_FRAMEWORK_DIR,
        help="Directory containing pulled Android framework JARs (override via OPEN_LINKLAN_FRAMEWORK_DIR)",
    )
    parser.add_argument(
        "--out",
        type=Path,
        default=DEFAULT_OUT,
        help="Output path for clean-room descriptor JSON",
    )
    parser.add_argument(
        "--classes",
        default="",
        help="Additional comma-separated binary class names to extract",
    )
    parser.add_argument(
        "--classes-file",
        default="",
        help="Optional newline-separated file of additional binary class names",
    )
    parser.add_argument(
        "--strict",
        action="store_true",
        help="Exit non-zero if any requested target class is missing from all JARs",
    )
    args = parser.parse_args(argv)

    targets = load_target_classes(args)
    manifest = extract_manifest(args.framework_dir, targets)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(format_manifest_json(manifest), encoding="utf-8")

    n_classes = len(manifest["classes"])
    n_fields = sum(len(c["fields"]) for c in manifest["classes"].values())
    n_methods = sum(len(c["methods"]) for c in manifest["classes"].values())
    missing = manifest["missing_classes"]
    print(
        f"wrote {args.out}: {n_classes} classes, {n_fields} fields, "
        f"{n_methods} methods, {len(missing)} missing"
    )
    if missing:
        print(f"missing classes: {', '.join(missing)}", file=sys.stderr)
        if args.strict:
            return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
