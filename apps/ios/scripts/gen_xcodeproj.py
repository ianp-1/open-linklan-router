#!/usr/bin/env python3
"""Deterministic Xcode project generator for OpenLinklan (objectVersion = 77)."""

from __future__ import annotations

import argparse
import hashlib
import sys
from pathlib import Path

IOS_ROOT = Path(__file__).resolve().parent.parent
REPO_ROOT = IOS_ROOT.parent.parent
VERSION_FILE = REPO_ROOT / "version.txt"
PROJECT_DIR = IOS_ROOT / "OpenLinklan.xcodeproj"
PBXPROJ_PATH = PROJECT_DIR / "project.pbxproj"
SCHEME_PATH = PROJECT_DIR / "xcshareddata" / "xcschemes" / "OpenLinklan.xcscheme"


def read_marketing_version() -> str:
    return VERSION_FILE.read_text(encoding="utf-8").strip()

DEPLOYMENT_TARGET = "26.0"
SWIFT_VERSION = "6.0"
BUNDLE_ID_APP = "com.openlinklan.ios"
BUNDLE_ID_WIDGETS = "com.openlinklan.ios.widgets"
BUNDLE_ID_TESTS = "com.openlinklan.ios.tests"


def oid(label: str) -> str:
    return hashlib.sha256(f"open-linklan-ios:{label}".encode("utf-8")).hexdigest()[:24].upper()


SYNC_FOLDERS = ("App", "Core", "Features", "Shared", "Widgets", "Tests")
EXCEPTIONS = {"App": ("App-Info.plist", "target_app"), "Widgets": ("Widgets-Info.plist", "target_widgets")}

TARGET_SPECS = [
    {
        "key": "app",
        "name": "OpenLinklan",
        "product": "OpenLinklan.app",
        "product_type": "com.apple.product-type.application",
        "ext": "wrapper.application",
        "sync_groups": ["App", "Core", "Features", "Shared"],
        "deps": ["dep_app_widgets"],
        "phases": ["sources", "frameworks", "resources", "embed"],
        "settings": {
            "ASSETCATALOG_COMPILER_APPICON_NAME": "AppIcon",
            "CODE_SIGN_ENTITLEMENTS": "Config/OpenLinklan.entitlements",
            "GENERATE_INFOPLIST_FILE": "NO",
            "INFOPLIST_FILE": "App/App-Info.plist",
            "LD_RUNPATH_SEARCH_PATHS": ["$(inherited)", "@executable_path/Frameworks"],
            "PRODUCT_BUNDLE_IDENTIFIER": BUNDLE_ID_APP,
            "SWIFT_EMIT_LOC_STRINGS": "YES",
        },
    },
    {
        "key": "widgets",
        "name": "OpenLinklanWidgets",
        "product": "OpenLinklanWidgets.appex",
        "product_type": "com.apple.product-type.app-extension",
        "ext": '"wrapper.app-extension"',
        "sync_groups": ["Widgets", "Shared"],
        "deps": [],
        "phases": ["sources", "frameworks", "resources"],
        "settings": {
            "APPLICATION_EXTENSION_API_ONLY": "YES",
            "CODE_SIGN_ENTITLEMENTS": "Config/Widgets.entitlements",
            "GENERATE_INFOPLIST_FILE": "NO",
            "INFOPLIST_FILE": "Widgets/Widgets-Info.plist",
            "LD_RUNPATH_SEARCH_PATHS": ["$(inherited)", "@executable_path/Frameworks", "@executable_path/../../Frameworks"],
            "PRODUCT_BUNDLE_IDENTIFIER": BUNDLE_ID_WIDGETS,
            "SKIP_INSTALL": "YES",
            "SWIFT_EMIT_LOC_STRINGS": "YES",
        },
    },
    {
        "key": "tests",
        "name": "OpenLinklanTests",
        "product": "OpenLinklanTests.xctest",
        "product_type": "com.apple.product-type.bundle.unit-test",
        "ext": "wrapper.cfbundle",
        "sync_groups": ["Tests"],
        "deps": ["dep_tests_app"],
        "phases": ["sources", "frameworks", "resources"],
        "settings": {
            "BUNDLE_LOADER": '"$(TEST_HOST)"',
            "GENERATE_INFOPLIST_FILE": "YES",
            "PRODUCT_BUNDLE_IDENTIFIER": BUNDLE_ID_TESTS,
            "TEST_HOST": '"$(BUILT_PRODUCTS_DIR)/OpenLinklan.app/$(BUNDLE_EXECUTABLE_FOLDER_PATH)/OpenLinklan"',
        },
    },
]


def fmt_settings(settings: dict[str, str | list[str]], indent: str = "\t\t\t\t") -> str:
    lines = []
    for k in sorted(settings):
        v = settings[k]
        if isinstance(v, list):
            items = "\n".join(f'{indent}\t"{item}",' for item in v)
            lines.append(f"{indent}{k} = (\n{items}\n{indent});")
        else:
            val = v if v.startswith('"') or v.isalnum() else f'"{v}"'
            suffix = " /* x-release-please-version */" if k == "MARKETING_VERSION" else ""
            lines.append(f"{indent}{k} = {val};{suffix}")
    return "\n".join(lines)


def render_pbxproj() -> str:
    p_id = oid("project")
    main_grp = oid("main_group")
    prod_grp = oid("products_group")
    ref_fix = oid("ref_contracts_fixtures")
    bf_fix_app = oid("bf_fixtures_app")
    bf_fix_tests = oid("bf_fixtures_tests")
    bf_embed = oid("bf_embed_widgets")

    sync_blocks, exc_blocks, file_refs, target_blocks = [], [], [], []
    phase_res, phase_src, phase_fw, cfg_blocks, cfg_lists = [], [], [], [], []

    for folder in SYNC_FOLDERS:
        gid = oid(f"sync_{folder}")
        exc_line = ""
        if folder in EXCEPTIONS:
            plist, tkey = EXCEPTIONS[folder]
            eid = oid(f"exc_{folder}")
            exc_blocks.append(
                f'\t\t{eid} = {{isa = PBXFileSystemSynchronizedBuildFileExceptionSet; '
                f'membershipExceptions = ("{plist}",); target = {oid(tkey)}; }};'
            )
            exc_line = f"\n\t\t\texceptions = ({eid},);"
        sync_blocks.append(
            f'\t\t{gid} /* {folder} */ = {{isa = PBXFileSystemSynchronizedRootGroup;{exc_line}\n'
            f'\t\t\tpath = {folder};\n\t\t\tsourceTree = "<group>";\n\t\t}};'
        )

    for spec in TARGET_SPECS:
        k, name = spec["key"], spec["name"]
        tid = oid(f"target_{k}")
        pid = oid(f"product_{k}")
        file_refs.append(
            f'\t\t{pid} /* {spec["product"]} */ = {{isa = PBXFileReference; explicitFileType = {spec["ext"]}; '
            f'includeInIndex = 0; path = {spec["product"]}; sourceTree = BUILT_PRODUCTS_DIR; }};'
        )
        phase_ids = []
        for ph in spec["phases"]:
            ph_id = oid(f"phase_{k}_{ph}")
            phase_ids.append(ph_id)
            if ph == "sources":
                phase_src.append(f"\t\t{ph_id} = {{isa = PBXSourcesBuildPhase; buildActionMask = 2147483647; files = (); runOnlyForDeploymentPostprocessing = 0; }};")
            elif ph == "frameworks":
                phase_fw.append(f"\t\t{ph_id} = {{isa = PBXFrameworksBuildPhase; buildActionMask = 2147483647; files = (); runOnlyForDeploymentPostprocessing = 0; }};")
            elif ph == "resources":
                rfiles = (
                    f"\n\t\t\t\t{bf_fix_app} /* fixtures in Resources */,"
                    if k == "app"
                    else (f"\n\t\t\t\t{bf_fix_tests} /* fixtures in Resources */," if k == "tests" else "")
                )
                phase_res.append(f"\t\t{ph_id} = {{isa = PBXResourcesBuildPhase; buildActionMask = 2147483647; files = ({rfiles}); runOnlyForDeploymentPostprocessing = 0; }};")

        clist = oid(f"cfg_list_{k}")
        c_ids = []
        for cname in ("Debug", "Release"):
            cid = oid(f"cfg_{k}_{cname}")
            c_ids.append(cid)
            merged = {
                "CODE_SIGN_STYLE": "Automatic",
                "PRODUCT_NAME": '"$(TARGET_NAME)"',
                "TARGETED_DEVICE_FAMILY": '"1,2"',
                **spec["settings"],
            }
            cfg_blocks.append(f"\t\t{cid} /* {cname} */ = {{\n\t\t\tisa = XCBuildConfiguration;\n\t\t\tbuildSettings = {{\n{fmt_settings(merged)}\n\t\t\t}};\n\t\t\tname = {cname};\n\t\t}};")
        cfg_lists.append(
            f"\t\t{clist} = {{isa = XCConfigurationList; buildConfigurations = ({c_ids[0]}, {c_ids[1]}); "
            f"defaultConfigurationIsVisible = 0; defaultConfigurationName = Release; }};"
        )
        groups_str = "\n".join(f"\t\t\t\t{oid(f'sync_{g}')} /* {g} */," for g in spec["sync_groups"])
        deps_str = "\n".join(f"\t\t\t\t{oid(d)}," for d in spec["deps"])
        phases_str = "\n".join(f"\t\t\t\t{pid_}," for pid_ in phase_ids)
        target_blocks.append(
            f'\t\t{tid} /* {name} */ = {{\n\t\t\tisa = PBXNativeTarget;\n\t\t\tbuildConfigurationList = {clist};\n'
            f'\t\t\tbuildPhases = (\n{phases_str}\n\t\t\t);\n\t\t\tbuildRules = ();\n'
            f'\t\t\tdependencies = (\n{deps_str}\n\t\t\t);\n\t\t\tfileSystemSynchronizedGroups = (\n{groups_str}\n\t\t\t);\n'
            f'\t\t\tname = {name};\n\t\t\tproductName = {name};\n\t\t\tproductReference = {pid};\n'
            f'\t\t\tproductType = "{spec["product_type"]}";\n\t\t}};'
        )

    proj_common = {
        "ALWAYS_SEARCH_USER_PATHS": "NO",
        "ASSETCATALOG_COMPILER_GENERATE_SWIFT_ASSET_SYMBOL_EXTENSIONS": "YES",
        "CLANG_ENABLE_MODULES": "YES",
        "CLANG_ENABLE_OBJC_ARC": "YES",
        "COPY_PHASE_STRIP": "NO",
        "CURRENT_PROJECT_VERSION": "1",
        "ENABLE_STRICT_OBJC_MSGSEND": "YES",
        "IPHONEOS_DEPLOYMENT_TARGET": DEPLOYMENT_TARGET,
        "LOCALIZATION_PREFERS_STRING_CATALOGS": "YES",
        "MARKETING_VERSION": read_marketing_version(),
        "SDKROOT": "iphoneos",
        "SUPPORTED_PLATFORMS": '"iphoneos iphonesimulator"',
        "SWIFT_STRICT_CONCURRENCY": "complete",
        "SWIFT_VERSION": SWIFT_VERSION,
    }
    proj_debug = {**proj_common, "DEBUG_INFORMATION_FORMAT": "dwarf", "ENABLE_TESTABILITY": "YES", "MTL_ENABLE_DEBUG_INFO": "INCLUDE_SOURCE", "ONLY_ACTIVE_ARCH": "YES", "SWIFT_ACTIVE_COMPILATION_CONDITIONS": '"DEBUG $(inherited)"', "SWIFT_OPTIMIZATION_LEVEL": '"-Onone"'}
    proj_release = {**proj_common, "DEBUG_INFORMATION_FORMAT": '"dwarf-with-dsym"', "ENABLE_NS_ASSERTIONS": "NO", "SWIFT_COMPILATION_MODE": "wholemodule", "VALIDATE_PRODUCT": "YES"}
    for cname, pset in (("Debug", proj_debug), ("Release", proj_release)):
        cid = oid(f"cfg_project_{cname}")
        cfg_blocks.append(f"\t\t{cid} /* {cname} */ = {{\n\t\t\tisa = XCBuildConfiguration;\n\t\t\tbuildSettings = {{\n{fmt_settings(pset)}\n\t\t\t}};\n\t\t\tname = {cname};\n\t\t}};")
    plist_cfg = oid("cfg_list_project")
    cfg_lists.append(f"\t\t{plist_cfg} = {{isa = XCConfigurationList; buildConfigurations = ({oid('cfg_project_Debug')}, {oid('cfg_project_Release')}); defaultConfigurationIsVisible = 0; defaultConfigurationName = Release; }};")

    nl = "\n"
    return f"""// !$*UTF8*$!
{{
\tarchiveVersion = 1;
\tclasses = {{}};
\tobjectVersion = 77;
\tobjects = {{
\t\t{bf_embed} = {{isa = PBXBuildFile; fileRef = {oid('product_widgets')}; settings = {{ATTRIBUTES = (RemoveHeadersOnCopy, ); }}; }};
\t\t{bf_fix_app} = {{isa = PBXBuildFile; fileRef = {ref_fix}; }};
\t\t{bf_fix_tests} = {{isa = PBXBuildFile; fileRef = {ref_fix}; }};
\t\t{oid('proxy_app_widgets')} = {{isa = PBXContainerItemProxy; containerPortal = {p_id}; proxyType = 1; remoteGlobalIDString = {oid('target_widgets')}; remoteInfo = OpenLinklanWidgets; }};
\t\t{oid('proxy_tests_app')} = {{isa = PBXContainerItemProxy; containerPortal = {p_id}; proxyType = 1; remoteGlobalIDString = {oid('target_app')}; remoteInfo = OpenLinklan; }};
\t\t{oid('phase_app_embed')} = {{isa = PBXCopyFilesBuildPhase; buildActionMask = 2147483647; dstPath = ""; dstSubfolderSpec = 13; files = ({bf_embed},); name = "Embed Foundation Extensions"; runOnlyForDeploymentPostprocessing = 0; }};
\t\t{ref_fix} = {{isa = PBXFileReference; lastKnownFileType = folder; name = fixtures; path = ../../contracts/fixtures; sourceTree = "<group>"; }};
{nl.join(file_refs)}
{nl.join(exc_blocks)}
{nl.join(sync_blocks)}
{nl.join(phase_fw)}
{nl.join(phase_res)}
{nl.join(phase_src)}
\t\t{main_grp} = {{isa = PBXGroup; children = ({', '.join(oid(f'sync_{f}') for f in SYNC_FOLDERS)}, {ref_fix}, {prod_grp}); sourceTree = "<group>"; }};
\t\t{prod_grp} = {{isa = PBXGroup; children = ({oid('product_app')}, {oid('product_widgets')}, {oid('product_tests')}); name = Products; sourceTree = "<group>"; }};
{nl.join(target_blocks)}
\t\t{p_id} = {{
\t\t\tisa = PBXProject;
\t\t\tattributes = {{BuildIndependentTargetsInParallel = 1; LastSwiftUpdateCheck = 2700; LastUpgradeCheck = 2700; TargetAttributes = {{{oid('target_app')} = {{CreatedOnToolsVersion = 27.0; }}; {oid('target_widgets')} = {{CreatedOnToolsVersion = 27.0; }}; {oid('target_tests')} = {{CreatedOnToolsVersion = 27.0; TestTargetID = {oid('target_app')}; }}; }}; }};
\t\t\tbuildConfigurationList = {plist_cfg};
\t\t\tdevelopmentRegion = en;
\t\t\thasScannedForEncodings = 0;
\t\t\tknownRegions = (en, Base);
\t\t\tmainGroup = {main_grp};
\t\t\tminimizedProjectReferenceProxies = 1;
\t\t\tpreferredProjectObjectVersion = 77;
\t\t\tproductRefGroup = {prod_grp};
\t\t\tprojectDirPath = "";
\t\t\tprojectRoot = "";
\t\t\ttargets = ({oid('target_app')}, {oid('target_widgets')}, {oid('target_tests')});
\t\t}};
\t\t{oid('dep_app_widgets')} = {{isa = PBXTargetDependency; target = {oid('target_widgets')}; targetProxy = {oid('proxy_app_widgets')}; }};
\t\t{oid('dep_tests_app')} = {{isa = PBXTargetDependency; target = {oid('target_app')}; targetProxy = {oid('proxy_tests_app')}; }};
{nl.join(cfg_blocks)}
{nl.join(cfg_lists)}
\t}};
\trootObject = {p_id};
}}
"""


def render_scheme() -> str:
    app_ref = (
        f'            <BuildableReference BuildableIdentifier = "primary" '
        f'BlueprintIdentifier = "{oid("target_app")}" BuildableName = "OpenLinklan.app" '
        f'BlueprintName = "OpenLinklan" ReferencedContainer = "container:OpenLinklan.xcodeproj" />'
    )
    widgets_ref = (
        f'            <BuildableReference BuildableIdentifier = "primary" '
        f'BlueprintIdentifier = "{oid("target_widgets")}" BuildableName = "OpenLinklanWidgets.appex" '
        f'BlueprintName = "OpenLinklanWidgets" ReferencedContainer = "container:OpenLinklan.xcodeproj" />'
    )
    test_ref = (
        f'            <BuildableReference BuildableIdentifier = "primary" '
        f'BlueprintIdentifier = "{oid("target_tests")}" BuildableName = "OpenLinklanTests.xctest" '
        f'BlueprintName = "OpenLinklanTests" ReferencedContainer = "container:OpenLinklan.xcodeproj" />'
    )
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<Scheme LastUpgradeVersion = "2700" version = "1.7">
   <BuildAction parallelizeBuildables = "YES" buildImplicitDependencies = "YES">
      <BuildActionEntries>
         <BuildActionEntry buildForTesting = "YES" buildForRunning = "YES" buildForProfiling = "YES" buildForArchiving = "YES" buildForAnalyzing = "YES">
{app_ref}
         </BuildActionEntry>
         <BuildActionEntry buildForTesting = "YES" buildForRunning = "YES" buildForProfiling = "YES" buildForArchiving = "YES" buildForAnalyzing = "YES">
{widgets_ref}
         </BuildActionEntry>
      </BuildActionEntries>
   </BuildAction>
   <TestAction buildConfiguration = "Debug" selectedDebuggerIdentifier = "Xcode.DebuggerFoundation.Debugger.LLDB" selectedLauncherIdentifier = "Xcode.DebuggerFoundation.Launcher.LLDB" shouldUseLaunchSchemeArgsEnv = "YES">
      <Testables>
         <TestableReference skipped = "NO" parallelizable = "NO">
{test_ref}
         </TestableReference>
      </Testables>
   </TestAction>
   <LaunchAction buildConfiguration = "Debug" selectedDebuggerIdentifier = "Xcode.DebuggerFoundation.Debugger.LLDB" selectedLauncherIdentifier = "Xcode.DebuggerFoundation.Launcher.LLDB" launchStyle = "0" useCustomWorkingDirectory = "NO" ignoresPersistentStateOnLaunch = "NO" debugDocumentVersioning = "YES" debugServiceExtension = "internal" allowLocationSimulation = "YES">
      <BuildableProductRunnable runnableDebuggingMode = "0">
{app_ref}
      </BuildableProductRunnable>
   </LaunchAction>
   <ProfileAction buildConfiguration = "Release" shouldUseLaunchSchemeArgsEnv = "YES" savedToolIdentifier = "" useCustomWorkingDirectory = "NO" debugDocumentVersioning = "YES">
      <BuildableProductRunnable runnableDebuggingMode = "0">
{app_ref}
      </BuildableProductRunnable>
   </ProfileAction>
   <AnalyzeAction buildConfiguration = "Debug" />
   <ArchiveAction buildConfiguration = "Release" revealArchiveInOrganizer = "YES" />
</Scheme>
"""


def check_outputs() -> int:
    if (IOS_ROOT / "Package.swift").exists():
        print("ERROR: Package.swift is forbidden (0 third-party SPM deps required).", file=sys.stderr)
        return 1
    expected = {PBXPROJ_PATH: render_pbxproj(), SCHEME_PATH: render_scheme()}
    for path, content in expected.items():
        if not path.is_file() or path.read_text(encoding="utf-8") != content:
            print(f"ERROR: Stale or missing {path}. Run gen_xcodeproj.py.", file=sys.stderr)
            return 1
    if "XCRemoteSwiftPackageReference" in expected[PBXPROJ_PATH]:
        print("ERROR: External SPM references are forbidden.", file=sys.stderr)
        return 1
    print("gen_xcodeproj check passed (objectVersion=77, iOS 26.0, Swift 6.0, 0 SPM deps).")
    return 0


def write_outputs() -> int:
    for folder in SYNC_FOLDERS:
        (IOS_ROOT / folder).mkdir(parents=True, exist_ok=True)
    SCHEME_PATH.parent.mkdir(parents=True, exist_ok=True)
    PBXPROJ_PATH.write_bytes(render_pbxproj().encode("utf-8"))
    SCHEME_PATH.write_bytes(render_scheme().encode("utf-8"))
    print(f"Generated {PROJECT_DIR}")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Generate deterministic OpenLinklan.xcodeproj")
    parser.add_argument("--check", action="store_true", help="Verify checked-in project matches generator.")
    return check_outputs() if parser.parse_args(argv).check else write_outputs()


if __name__ == "__main__":
    raise SystemExit(main())
