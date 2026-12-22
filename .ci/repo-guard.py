#!/usr/bin/env python3
"""Zero-dependency repository guard for modularity, AGENTS.md, and hygiene."""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

DEFAULT_CONFIG = {
    "warn_lines": 900,
    "max_lines": 1200,
    "max_agents_bytes": 12000,
    "max_agents_lines": 150,
    "required_headings": [],
    "exclude_globs": [
        "**/*.md", "**/*.json", "**/*.yml", "**/*.yaml", "**/*.lock", "**/lockfile*",
        "**/*.sql", "**/migrations/**", "**/fixtures/**", "**/vendor/**", "**/dist/**",
        "**/build/**", "**/node_modules/**", "**/.git/**", "**/*.png", "**/*.jpg",
        "**/*.svg", "**/*.ico", "**/*.woff*", ".ci/**", ".githooks/**",
    ],
}
ALLOWED_ENV = {".env.example", ".env.sample", ".env.template"}
PR_TITLE_RE = re.compile(
    r"^(feat|fix|docs|style|refactor|perf|test|build|ci|chore|revert)(\([A-Za-z0-9._/-]+\))?!?: \S.*$"
)
FORBIDDEN_EXT = (".pem", ".key", ".p8", ".pk8", ".p12", ".pfx", ".keystore", ".jks", ".bak", ".orig")
FORBIDDEN_PREFIXES = ("id_rsa", "id_ed25519", "id_ecdsa", "id_dsa")
FORBIDDEN_NAMES = {".ds_store", "thumbs.db"}
PRIVATE_KEY_RE = re.compile(rb"-----BEGIN (?:[A-Z0-9 ]+ )?PRIVATE KEY-----")
SECURITY_SCAN_EXT = (".swift", ".rs", ".ts", ".tsx", ".plist", ".toml", ".xml", ".py", ".sh")
ATS_BYPASS_RE = re.compile(
    rb"NSAllowsArbitraryLoads\s*(?:</key>\s*<true/>|=\s*true)|danger_accept_invalid_certs\(\s*true\s*\)"
)
HARDCODED_CRED_RE = re.compile(
    rb"""(?:logon_pwd|wifi_pwd|securePsk)\s*[:=]\s*["']([^"'\r\n]{4,})["']""",
    re.IGNORECASE,
)
PLACEHOLDER_CRED_RE = re.compile(r"(?:example|test|placeholder|demo|changeme|dummy)", re.IGNORECASE)
UI_IOS_PREFIXES = ("apps/ios/App/", "apps/ios/Features/", "apps/ios/Core/Design/")
UI_VIEWPORT_RE = re.compile(r"\b(?:min-)?h-screen\b")
UI_TRANSITION_ALL_RE = re.compile(r"\btransition-all\b")
UI_SUB_13PX_RE = re.compile(r"\btext-xs\b|text-\[1[012]px\]")
COMMENT_STRIP_RE = re.compile(
    r'"(?:\\[\s\S]|[^"\\])*"|\'(?:\\[\s\S]|[^\'\\])*\'|`(?:\\[\s\S]|[^`\\])*`|//[^\n]*|/\*[\s\S]*?(?:\*/|$)'
)
BOOT_STUB_ACTION_RE = re.compile(r'"(com\.openlinklan\.bootstub\.ACTION_[A-Z0-9_]+)"')
JAVA_EXTRA_READ_RE = re.compile(
    r'\b(?:getStringExtra|getIntExtra|getBooleanExtra|getLongExtra|hasExtra)\(\s*"([A-Za-z0-9_]+)"'
)
RUST_EXTRA_INLINE_RE = re.compile(r'"--e[sizl]"\s*,\s*"([A-Za-z0-9_]+)"')
RUST_EXTRA_PUSH_RE = re.compile(
    r'\.push\(\s*"--e[sizl]"\s*\)\s*;\s*[A-Za-z0-9_.]+\.push\(\s*"([A-Za-z0-9_]+)"\s*\)'
)
RUST_CFG_TEST_RE = re.compile(r"^\s*#\[cfg\(test\)\]", re.MULTILINE)
RUST_DEAD_ALLOW_RE = re.compile(r"#\[\s*allow\s*\([^)]*\b(?:dead_code|unused(?:_[a-z]+)?)\b[^)]*\)\s*\]")
RUST_INSTANT_NOW_RE = re.compile(r"\bInstant::now\s*\(")
IOS_ASYNC_BYTES_LINES_RE = re.compile(
    r"\b(?:AsyncBytes|bytes)\s*\.\s*lines\b|\bURLSession\b[^\n]*\.bytes\([^\n]*\.lines\b|\bfor\s+try\s+await\b[^\n]*\.lines\b"
)
WEB_SW_REGISTER_RE = re.compile(r"\bnavigator\.serviceWorker\.register\s*\(")
WEB_SW_FETCH_CACHE_RE = re.compile(r"""addEventListener\s*\(\s*["']fetch["']|\bcaches\.open\s*\(""")
HW_HAZARD_RE = re.compile(
    r"-wifipa="
    r"|\ballowModifyRoPro\b"
    r"|(?:\b(?:setprop|resetprop)\s+[^\n]*persist\.sys\.usb\.config\b|\.setprop\s*\(\s*[\"']persist\.sys\.usb\.config[\"'])"
    r"|/dev/block/(?:platform/[^/\s\"']+/|)?by-name/(?:nvram|nvdata|nvcfg|protect1|protect2|proinfo|boot_[ab]?|vendor_boot_[ab]?|vbmeta(?:_[a-z]+)?|super|preloader_[ab]?|seccfg|otp)\b"
)
HW_HAZARD_ALLOWLIST = {"scripts/lib/hil-adb.mjs"}
HW_HAZARD_SCAN_EXT = (".rs", ".sh", ".py", ".mjs", ".js", ".ts", ".tsx", ".java", ".swift", ".c", ".h", ".xml", ".toml")
MD_LINK_RE = re.compile(r"(?<!`)\[[^\]]*\]\(([^)]+)\)")
MD_REPO_PATH_RE = re.compile(
    r"`((?:apps|docs|crates|tools|contracts|formal|scripts|\.agents|\.ci|\.github|\.impeccable)/[A-Za-z0-9._/\-*{}]+)`"
)
MD_BUN_SCRIPT_RE = re.compile(r"bun run --cwd apps/web ([A-Za-z0-9:_-]+)")
MD_HEADING_RE = re.compile(r"^#{1,6}\s+(.*)$")
MD_INTEGRITY_ROOTS = {"AGENTS.md", "README.md", "PRODUCT.md", "apps/cli/SKILL.md"}
MAX_SCAN_BYTES = 2 * 1024 * 1024


def norm_path(path: str) -> str:
    rel = path.replace("\\", "/")
    while rel.startswith("./"):
        rel = rel[2:]
    return rel


def glob_to_regex(pattern: str) -> str:
    pat = norm_path(pattern.strip())
    i, out = 0, []
    while i < len(pat):
        if pat.startswith("**/", i):
            out.append("(?:.*/)?")
            i += 3
        elif pat.startswith("**", i):
            out.append(".*")
            i += 2
        elif pat[i] == "*":
            out.append("[^/]*")
            i += 1
        elif pat[i] == "?":
            out.append("[^/]")
            i += 1
        else:
            out.append(re.escape(pat[i]))
            i += 1
    return "".join(out)


def compile_excludes(patterns: list[str]) -> re.Pattern[str] | None:
    if not patterns:
        return None
    return re.compile("^(?:" + "|".join(glob_to_regex(g) for g in patterns) + ")$")


def run_git(root: Path, args: list[str]) -> subprocess.CompletedProcess[bytes]:
    return subprocess.run(
        ["git", *args],
        cwd=str(root),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )


def git_paths(root: Path, args: list[str]) -> list[str] | None:
    proc = run_git(root, args)
    if proc.returncode != 0:
        return None
    return [
        norm_path(item.decode("utf-8", "surrogateescape"))
        for item in proc.stdout.split(b"\0")
        if item
    ]


def walk_repo(root: Path) -> list[str]:
    found: list[str] = []
    root_s = str(root)
    prefix_len = len(root_s) + (0 if root_s.endswith(os.sep) else 1)
    for dirpath, dirnames, filenames in os.walk(root_s):
        dirnames[:] = sorted(d for d in dirnames if d != ".git")
        rel_dir = norm_path(dirpath[prefix_len:]) if len(dirpath) > prefix_len else ""
        for name in sorted(filenames):
            found.append(f"{rel_dir}/{name}" if rel_dir else name)
    return found


def find_root() -> Path:
    cwd = Path.cwd()
    if (cwd / ".ci" / "guard.json").is_file() or (cwd / "AGENTS.md").is_file():
        return cwd
    proc = run_git(cwd, ["rev-parse", "--show-toplevel"])
    if proc.returncode == 0:
        top = proc.stdout.decode("utf-8", "surrogateescape").strip()
        if top:
            return Path(top)
    return cwd


def load_config(root: Path) -> dict:
    cfg = dict(DEFAULT_CONFIG)
    try:
        with open(root / ".ci" / "guard.json", "r", encoding="utf-8") as fh:
            cfg.update(json.load(fh))
    except OSError:
        pass
    return cfg


def _strip_comment_match(m: re.Match[str]) -> str:
    s = m.group(0)
    if s[0] != "/":
        return s
    return "\n" * s.count("\n") if s.startswith("/*") else ""


def strip_comments_preserve_lines(source: str) -> str:
    return COMMENT_STRIP_RE.sub(_strip_comment_match, source)


def strip_hash_comments_preserve_lines(source: str) -> str:
    out: list[str] = []
    for line in source.splitlines():
        s = line.lstrip()
        out.append("" if s.startswith("#") else line)
    return "\n".join(out)


def github_slug(heading: str) -> str:
    s = heading.strip().lower()
    s = re.sub(r"`([^`]*)`", r"\1", s)
    s = re.sub(r"[^\w\s-]", "", s)
    return s.replace(" ", "-")


def collect_md_headings(raw: bytes) -> set[str]:
    slugs: set[str] = set()
    counts: dict[str, int] = {}
    for line in raw.decode("utf-8", errors="replace").splitlines():
        m = MD_HEADING_RE.match(line)
        if m:
            base = github_slug(m.group(1))
            n = counts.get(base, 0)
            counts[base] = n + 1
            slugs.add(base if n == 0 else f"{base}-{n}")
    return slugs


class FileCache:
    """Single-pass file byte cache (avoids redundant stat()+open() per check)."""

    def __init__(self, root: Path) -> None:
        self.root_s = str(root)
        self._data: dict[str, bytes | None] = {}

    def get(self, rel: str) -> bytes | None:
        if rel in self._data:
            return self._data[rel]
        try:
            with open(os.path.join(self.root_s, rel), "rb") as fh:
                data = fh.read()
        except OSError:
            data = None
        self._data[rel] = data
        return data


def check_files_single_pass(
    files: list[str],
    cache: FileCache,
    exclude_re: re.Pattern[str] | None,
    warn_lines: int,
    max_lines: int,
    warnings: list[str],
    errors: list[str],
) -> None:
    """Run secrets, security hygiene, UI hygiene, Rust dead-allows, and modularity in one read per file."""
    for rel in files:
        name = rel.rsplit("/", 1)[-1]
        lower_name = name.lower()
        lower_rel = rel.lower()

        # 1. Filename-based secret/hygiene checks
        secret_blocked = False
        if (lower_name == ".env" or lower_name.startswith(".env.")) and lower_name not in ALLOWED_ENV:
            errors.append(f"Forbidden env file '{rel}' (only .env.example/.sample/.template allowed).")
            secret_blocked = True
        elif lower_name.endswith(FORBIDDEN_EXT):
            errors.append(f"Forbidden secret/backup file '{rel}'.")
            secret_blocked = True
        elif lower_name.startswith(FORBIDDEN_PREFIXES) or lower_name in FORBIDDEN_NAMES:
            errors.append(f"Forbidden key/OS hygiene file '{rel}'.")
            secret_blocked = True

        in_ci = rel.startswith((".ci/", ".githooks/"))
        need_secret_scan = not secret_blocked and not in_ci
        need_sec_hygiene = not in_ci and not rel.startswith("docs/") and lower_rel.endswith(SECURITY_SCAN_EXT)
        is_web_ui = rel.startswith("apps/web/src/") and rel.endswith((".ts", ".tsx"))
        is_ios_ui = rel.startswith(UI_IOS_PREFIXES) and rel.endswith(".swift")
        need_ui = is_web_ui or is_ios_ui
        need_rust_allow = (
            rel.endswith(".rs")
            and rel.startswith(("apps/api/src/", "crates/", "tools/sim-la7/src/"))
            and "/tests/" not in rel
            and not rel.endswith(("_tests.rs", "test_support.rs", "test_harness.rs"))
        )
        need_hw_hazard = (
            rel.startswith(("apps/", "scripts/"))
            and lower_rel.endswith(HW_HAZARD_SCAN_EXT)
            and rel not in HW_HAZARD_ALLOWLIST
            and "/tests/" not in rel
            and not rel.endswith(("_tests.rs", "/tests.rs", "Tests.java", "Test.java"))
        )
        need_ios_sse = rel.startswith("apps/ios/") and rel.endswith(".swift") and not rel.startswith("apps/ios/Tests/")
        need_web_sw = (is_web_ui and rel != "apps/web/src/lib/webPush.ts") or rel == "apps/web/public/sw.js"
        need_boottime_ttl = (
            rel.endswith(".rs")
            and (
                rel.startswith("apps/api/src/httpd/auth/")
                or (rel.startswith("apps/api/src/updater/") and rel != "apps/api/src/updater/mod.rs")
            )
            and not rel.endswith(("_tests.rs", "/tests.rs"))
        )
        need_modularity = not (exclude_re is not None and exclude_re.match(rel))

        if not (
            need_secret_scan
            or need_sec_hygiene
            or need_ui
            or need_rust_allow
            or need_hw_hazard
            or need_ios_sse
            or need_web_sw
            or need_boottime_ttl
            or need_modularity
        ):
            continue

        raw = cache.get(rel)
        if raw is None:
            continue
        raw_len = len(raw)

        # 1b. Private key scan (literal precheck before regex)
        if need_secret_scan and raw_len <= MAX_SCAN_BYTES and b"PRIVATE KEY-----" in raw:
            if PRIVATE_KEY_RE.search(raw):
                errors.append(f"Private key material detected in '{rel}'.")

        # 2. Security hygiene (fast C-level byte prechecks before regex)
        if need_sec_hygiene and raw_len <= MAX_SCAN_BYTES:
            if (b"NSAllowsArbitraryLoads" in raw or b"danger_accept_invalid_certs" in raw) and ATS_BYPASS_RE.search(raw):
                errors.append(f"Insecure TLS/ATS bypass detected in '{rel}'.")
            low_raw = raw.lower()
            if b"logon_pwd" in low_raw or b"wifi_pwd" in low_raw or b"securepsk" in low_raw:
                for m in HARDCODED_CRED_RE.finditer(raw):
                    val = m.group(1).decode("utf-8", errors="ignore")
                    if not PLACEHOLDER_CRED_RE.search(val):
                        errors.append(f"Potential hardcoded credential in '{rel}'.")

        text: str | None = None

        # 3. UI hygiene (fast byte precheck + C-regex comment stripper)
        if need_ui and is_web_ui and raw_len <= MAX_SCAN_BYTES:
            maybe_hit = (
                b"h-screen" in raw
                or b"transition-all" in raw
                or b"text-xs" in raw
                or b"text-[1" in raw
            )
            if maybe_hit:
                text = raw.decode("utf-8", errors="replace")
                stripped = strip_comments_preserve_lines(text)
                for idx, line in enumerate(stripped.splitlines(), start=1):
                    if UI_VIEWPORT_RE.search(line):
                        errors.append(f"UI hygiene: {rel}:{idx} uses h-screen/min-h-screen (use h-dvh/min-h-dvh).")
                    if UI_TRANSITION_ALL_RE.search(line):
                        errors.append(f"UI hygiene: {rel}:{idx} uses transition-all (specify concrete properties).")
                    if UI_SUB_13PX_RE.search(line):
                        errors.append(f"UI hygiene: {rel}:{idx} uses sub-13px Tailwind text class.")

        # 4. Rust dead/unused allow attributes
        if need_rust_allow and b"allow" in raw:
            if text is None:
                text = raw.decode("utf-8", errors="replace")
            head = text.split("#[cfg(test)]", 1)[0]
            if RUST_DEAD_ALLOW_RE.search(head):
                for idx, line in enumerate(head.splitlines(), 1):
                    if RUST_DEAD_ALLOW_RE.search(line):
                        errors.append(f"Unapproved Rust dead/unused allow attribute in '{rel}:{idx}': {line.strip()}")

        # 4b. Compiled prose safety & correctness guards
        if need_hw_hazard and raw_len <= MAX_SCAN_BYTES and (
            b"wifipa" in raw
            or b"allowModifyRoPro" in raw
            or b"persist.sys.usb.config" in raw
            or b"/dev/block/" in raw
        ):
            if text is None:
                text = raw.decode("utf-8", errors="replace")
            body = text.split("#[cfg(test)]", 1)[0] if rel.endswith(".rs") else text
            cleaned = (
                strip_hash_comments_preserve_lines(body)
                if lower_rel.endswith((".sh", ".py", ".toml"))
                else strip_comments_preserve_lines(body)
            )
            for idx, line in enumerate(cleaned.splitlines(), start=1):
                if HW_HAZARD_RE.search(line):
                    errors.append(f"LA7-5G hardware hazard in '{rel}:{idx}': {line.strip()[:100]}")

        if need_ios_sse and raw_len <= MAX_SCAN_BYTES and b".lines" in raw:
            if text is None:
                text = raw.decode("utf-8", errors="replace")
            cleaned = strip_comments_preserve_lines(text)
            for idx, line in enumerate(cleaned.splitlines(), start=1):
                if IOS_ASYNC_BYTES_LINES_RE.search(line):
                    errors.append(
                        f"iOS SSE hazard: '{rel}:{idx}' uses AsyncBytes .lines (silently strips \\n\\n SSE delimiters)."
                    )

        if need_web_sw and raw_len <= MAX_SCAN_BYTES:
            if rel == "apps/web/public/sw.js":
                if b"fetch" in raw or b"caches" in raw:
                    if text is None:
                        text = raw.decode("utf-8", errors="replace")
                    cleaned = strip_comments_preserve_lines(text)
                    for idx, line in enumerate(cleaned.splitlines(), start=1):
                        if WEB_SW_FETCH_CACHE_RE.search(line):
                            errors.append(
                                f"Web ServiceWorker hazard: '{rel}:{idx}' must stay push-only (no fetch/Cache API interception)."
                            )
            elif b"serviceWorker" in raw:
                if text is None:
                    text = raw.decode("utf-8", errors="replace")
                cleaned = strip_comments_preserve_lines(text)
                for idx, line in enumerate(cleaned.splitlines(), start=1):
                    if WEB_SW_REGISTER_RE.search(line):
                        errors.append(
                            f"Web ServiceWorker hazard: '{rel}:{idx}' calls navigator.serviceWorker.register outside webPush.ts."
                        )

        if need_boottime_ttl and raw_len <= MAX_SCAN_BYTES and b"Instant::now" in raw:
            if text is None:
                text = raw.decode("utf-8", errors="replace")
            head = strip_comments_preserve_lines(text.split("#[cfg(test)]", 1)[0])
            for idx, line in enumerate(head.splitlines(), start=1):
                if RUST_INSTANT_NOW_RE.search(line):
                    errors.append(
                        f"Suspend-unsafe clock: '{rel}:{idx}' uses Instant::now() (use CLOCK_BOOTTIME for auth/OTA TTLs)."
                    )

        # 5. Modularity line limits (non_blank <= total_lines, so skip decode/strip when total < warn_lines)
        if need_modularity and b"\x00" not in raw and raw.count(b"\n") + 1 >= warn_lines:
            if text is None:
                text = raw.decode("utf-8", errors="replace")
            non_blank = sum(1 for line in text.splitlines() if line.strip())
            if non_blank > max_lines:
                errors.append(
                    f"{rel}: {non_blank} non-blank lines exceeds max_lines ({max_lines}). "
                    "Split by responsibility into smaller modules, or exempt generated/vendor files in .ci/guard.json."
                )
            elif non_blank >= warn_lines:
                warnings.append(
                    f"{rel}: {non_blank} non-blank lines (>= warn_lines {warn_lines}); consider splitting."
                )


def check_agents_md(root: Path, all_files: list[str], cache: FileCache, cfg: dict, errors: list[str]) -> None:
    agents_raw = cache.get("AGENTS.md")
    if agents_raw is None:
        errors.append("Missing required AGENTS.md at repository root.")
    else:
        max_bytes = cfg.get("max_agents_bytes")
        if max_bytes and len(agents_raw) > int(max_bytes):
            errors.append(f"AGENTS.md is {len(agents_raw)} bytes (max {max_bytes}). Move details to docs/.")
        agents_text = agents_raw.decode("utf-8", errors="replace")
        line_count = len(agents_text.splitlines())
        max_lines = cfg.get("max_agents_lines")
        if max_lines and line_count > int(max_lines):
            errors.append(f"AGENTS.md has {line_count} lines (max {max_lines}). Trim to budget.")
        for heading in cfg.get("required_headings") or []:
            if not re.search(rf"^{re.escape(heading)}\s*$", agents_text, re.MULTILINE):
                errors.append(f"AGENTS.md missing required heading: '{heading}'.")


def check_boot_stub_intent_contract(root: Path, all_files: list[str], cache: FileCache, errors: list[str]) -> None:
    if not (root / "apps/api/boot-stub/src").is_dir() or not (root / "apps/api/src").is_dir():
        return

    java_actions: set[str] = set()
    java_keys: set[str] = set()
    for rel in all_files:
        if not (rel.startswith("apps/api/boot-stub/src/") and rel.endswith(".java")):
            continue
        raw = cache.get(rel)
        if raw is None:
            continue
        stripped = strip_comments_preserve_lines(raw.decode("utf-8", errors="replace"))
        java_actions.update(BOOT_STUB_ACTION_RE.findall(stripped))
        java_keys.update(JAVA_EXTRA_READ_RE.findall(stripped))

    for rel in all_files:
        if not (rel.startswith("apps/api/src/") and rel.endswith(".rs")):
            continue
        if rel.endswith(("_tests.rs", "/tests.rs")) or rel == "apps/api/src/tests.rs":
            continue
        raw = cache.get(rel)
        if raw is None or (b"com.openlinklan.bootstub" not in raw and b'"--e' not in raw):
            continue
        text = raw.decode("utf-8", errors="replace")
        m_test = RUST_CFG_TEST_RE.search(text)
        if m_test:
            text = text[: m_test.start()]
        stripped = strip_comments_preserve_lines(text)
        if (
            "com.openlinklan.bootstub" not in stripped
            and not RUST_EXTRA_INLINE_RE.search(stripped)
            and not RUST_EXTRA_PUSH_RE.search(stripped)
        ):
            continue

        actions = list(BOOT_STUB_ACTION_RE.finditer(stripped))
        if not actions and "com.openlinklan.bootstub" not in stripped:
            continue

        for am in actions:
            action = am.group(1)
            if action not in java_actions:
                errors.append(
                    f"boot-stub intent contract: {rel} emits action '{action}', "
                    "but no Java file in apps/api/boot-stub/src defines it."
                )

        def nearest_action(pos: int) -> str:
            if not actions:
                return "unknown_action"
            prev = [am for am in actions if am.start() <= pos]
            if prev and pos - prev[-1].end() <= 1500:
                return prev[-1].group(1)
            nxt = [am for am in actions if am.start() > pos]
            if nxt and nxt[0].start() - pos <= 1500:
                return nxt[0].group(1)
            return actions[0].group(1)

        seen_missing: set[tuple[str, str]] = set()
        for rx in (RUST_EXTRA_INLINE_RE, RUST_EXTRA_PUSH_RE):
            for em in rx.finditer(stripped):
                key = em.group(1)
                if key not in java_keys:
                    action = nearest_action(em.start())
                    sig = (action, key)
                    if sig in seen_missing:
                        continue
                    seen_missing.add(sig)
                    errors.append(
                        f"boot-stub intent contract: {rel} emits extra '{key}' for action '{action}', "
                        "but no Java file in apps/api/boot-stub/src reads it via get*Extra/hasExtra."
                    )


def check_markdown_integrity(root: Path, all_files: list[str], cache: FileCache, errors: list[str]) -> None:
    """Validate relative markdown links, anchors, backticked repo paths, and bun scripts."""
    web_scripts: set[str] | None = None
    pkg_raw = cache.get("apps/web/package.json")
    if pkg_raw is not None:
        try:
            web_scripts = set(json.loads(pkg_raw.decode("utf-8")).get("scripts", {}).keys())
        except Exception:
            web_scripts = None

    headings_cache: dict[Path, set[str]] = {}
    root_resolved = root.resolve()

    for rel in all_files:
        if not rel.endswith(".md"):
            continue
        if not (rel.startswith(("docs/", ".agents/")) or rel in MD_INTEGRITY_ROOTS):
            continue
        raw = cache.get(rel)
        if raw is None or len(raw) > MAX_SCAN_BYTES:
            continue
        text = raw.decode("utf-8", errors="replace")
        p = root / rel
        in_fence = False
        for idx, line in enumerate(text.splitlines(), start=1):
            if line.strip().startswith("```"):
                in_fence = not in_fence
                continue
            if not in_fence:
                no_code = re.sub(r"`[^`]*`", "", line)
                for m in MD_LINK_RE.finditer(no_code):
                    target = m.group(1).strip()
                    if target.startswith(("http://", "https://", "mailto:", "tel:")):
                        continue
                    tfile, anchor = target.split("#", 1) if "#" in target else (target, "")
                    resolved = p.resolve() if not tfile else (p.parent / tfile).resolve()
                    if not resolved.exists():
                        errors.append(f"Markdown broken link: {rel}:{idx} -> ({target})")
                    elif anchor and resolved.suffix.lower() == ".md":
                        if resolved not in headings_cache:
                            try:
                                rel_target = resolved.relative_to(root_resolved).as_posix()
                                target_raw = cache.get(rel_target)
                            except ValueError:
                                target_raw = None
                            if target_raw is None:
                                try:
                                    target_raw = resolved.read_bytes()
                                except OSError:
                                    target_raw = b""
                            headings_cache[resolved] = collect_md_headings(target_raw)
                        if anchor not in headings_cache[resolved]:
                            errors.append(f"Markdown broken anchor: {rel}:{idx} -> ({target})")
            for m in MD_REPO_PATH_RE.finditer(line):
                cand = m.group(1).rstrip("/")
                if any(ch in cand for ch in ("*", "{", "}", "<", ">", "...")) or cand == "apps/web/dist":
                    continue
                cand_clean = re.sub(r":\d+(?:-\d+)?$", "", cand)
                if not (root / cand_clean).exists():
                    errors.append(f"Markdown broken repo path: {rel}:{idx} -> `{cand}`")
            if web_scripts is not None:
                for m in MD_BUN_SCRIPT_RE.finditer(line):
                    if m.group(1) not in web_scripts:
                        errors.append(f"Markdown unknown web bun script: {rel}:{idx} -> `{m.group(1)}`")


def check_formal_coverage(root: Path, all_files: list[str], cache: FileCache, errors: list[str]) -> None:
    """Ensure every formal/*.cfg has a paired _Buggy.cfg, .tla module, and CI coverage in .ci/run-ci.sh."""
    cfgs = [rel for rel in all_files if rel.startswith("formal/") and rel.endswith(".cfg")]
    if not cfgs:
        return
    tla_mods = {
        rel[len("formal/") : -len(".tla")]
        for rel in all_files
        if rel.startswith("formal/") and rel.endswith(".tla")
    }
    pos_names: set[str] = set()
    buggy_names: set[str] = set()
    for rel in cfgs:
        stem = rel[len("formal/") : -len(".cfg")]
        if stem.endswith("_Buggy"):
            buggy_names.add(stem[: -len("_Buggy")])
        else:
            pos_names.add(stem)

    for name in sorted(pos_names - buggy_names):
        errors.append(f"TLA+ coverage: formal/{name}.cfg is missing paired formal/{name}_Buggy.cfg.")
    for name in sorted(buggy_names - pos_names):
        errors.append(f"TLA+ coverage: formal/{name}_Buggy.cfg is missing paired formal/{name}.cfg.")
    for name in sorted(pos_names):
        mod = name if name in tla_mods else name.split("_", 1)[0]
        if mod not in tla_mods:
            errors.append(f"TLA+ coverage: formal/{name}.cfg has no matching formal/{mod}.tla module.")

    ci_raw = cache.get(".ci/run-ci.sh")
    if ci_raw is None:
        return
    ci_text = ci_raw.decode("utf-8", errors="replace")
    dynamic_scan = "formal/*.cfg" in ci_text
    if not dynamic_scan:
        for name in sorted(pos_names):
            if not re.search(rf"\b{re.escape(name)}\b", ci_text):
                errors.append(f"TLA+ coverage: formal/{name}.cfg is not executed in .ci/run-ci.sh.")


def run_self_tests() -> int:
    """Negative & positive self-tests proving every compiled repo-guard rule triggers reliably."""
    failures: list[str] = []

    def expect_case(name: str, files: dict[str, str], want_substr: str | None) -> None:
        with tempfile.TemporaryDirectory(prefix="repo-guard-self-test-") as td:
            root = Path(td)
            all_rel: list[str] = []
            for rel, content in files.items():
                p = root / rel
                p.parent.mkdir(parents=True, exist_ok=True)
                p.write_text(content, encoding="utf-8")
                all_rel.append(rel)
            all_rel.sort()
            cache = FileCache(root)
            errs: list[str] = []
            warns: list[str] = []
            check_files_single_pass(all_rel, cache, None, 900, 1200, warns, errs)
            check_markdown_integrity(root, all_rel, cache, errs)
            check_formal_coverage(root, all_rel, cache, errs)
            if want_substr is None:
                if errs:
                    failures.append(f"{name}: expected 0 errors, got {errs}")
            elif not any(want_substr in e for e in errs):
                failures.append(f"{name}: expected error containing {want_substr!r}, got {errs}")

    expect_case("hw_wifipa_ban", {"scripts/bad.sh": "ktecmdexec -wifipa=1\n"}, "LA7-5G hardware hazard")
    expect_case("hw_ropro_ban", {"apps/api/src/x.rs": "const F: &str = \"allowModifyRoPro\";\n"}, "LA7-5G hardware hazard")
    expect_case("hw_usb_write_ban", {"scripts/bad.sh": "setprop persist.sys.usb.config mtp\n"}, "LA7-5G hardware hazard")
    expect_case("hw_usb_read_ok", {"scripts/ok.sh": "getprop persist.sys.usb.config\n"}, None)
    expect_case("hw_partition_ban", {"scripts/bad.sh": "dd of=/dev/block/by-name/nvram\n"}, "LA7-5G hardware hazard")
    expect_case("hw_comment_ok", {"scripts/ok.sh": "# never run -wifipa= or write /dev/block/by-name/nvram\n"}, None)
    expect_case(
        "ios_async_bytes_lines_ban",
        {"apps/ios/Core/Sse.swift": "for try await line in bytes.lines { print(line) }\n"},
        "iOS SSE hazard",
    )
    expect_case(
        "ios_comment_and_struct_lines_ok",
        {"apps/ios/Core/Sse.swift": "// AsyncBytes.lines is banned\nlet x = logs.lines\n"},
        None,
    )
    expect_case(
        "web_sw_register_ban",
        {"apps/web/src/main.tsx": "navigator.serviceWorker.register('/sw.js');\n"},
        "Web ServiceWorker hazard",
    )
    expect_case(
        "web_sw_webpush_ok",
        {"apps/web/src/lib/webPush.ts": "navigator.serviceWorker.register('/sw.js');\n"},
        None,
    )
    expect_case(
        "web_sw_fetch_ban",
        {"apps/web/public/sw.js": "self.addEventListener('fetch', () => {});\n"},
        "Web ServiceWorker hazard",
    )
    expect_case(
        "rust_instant_auth_ban",
        {"apps/api/src/httpd/auth/sessions.rs": "let t = std::time::Instant::now();\n"},
        "Suspend-unsafe clock",
    )
    expect_case(
        "rust_instant_updater_state_ban",
        {"apps/api/src/updater/state.rs": "let t = Instant::now();\n"},
        "Suspend-unsafe clock",
    )
    expect_case(
        "rust_instant_updater_mod_ok",
        {"apps/api/src/updater/mod.rs": "let mut last_emit = std::time::Instant::now();\n"},
        None,
    )
    expect_case(
        "md_broken_link_ban",
        {"docs/a.md": "See [missing](missing.md).\n"},
        "Markdown broken link",
    )
    expect_case(
        "md_broken_path_ban",
        {"docs/a.md": "Check `apps/api/src/does_not_exist.rs`.\n"},
        "Markdown broken repo path",
    )
    expect_case(
        "md_valid_link_and_anchor_ok",
        {"docs/a.md": "# Hello World\nSee [self](#hello-world) and `docs/a.md`.\n"},
        None,
    )
    expect_case(
        "formal_missing_buggy_ban",
        {"formal/NewSpec.tla": "", "formal/NewSpec.cfg": "", ".ci/run-ci.sh": "for f in formal/*.cfg; do :; done\n"},
        "missing paired formal/NewSpec_Buggy.cfg",
    )
    expect_case(
        "formal_missing_ci_ban",
        {"formal/NewSpec.tla": "", "formal/NewSpec.cfg": "", "formal/NewSpec_Buggy.cfg": "", ".ci/run-ci.sh": "echo none\n"},
        "is not executed in .ci/run-ci.sh",
    )
    expect_case(
        "formal_dynamic_ci_ok",
        {
            "formal/NewSpec.tla": "",
            "formal/NewSpec.cfg": "",
            "formal/NewSpec_Buggy.cfg": "",
            ".ci/run-ci.sh": "for cfg in formal/*.cfg; do :; done\n",
        },
        None,
    )
    expect_case(
        "ats_bypass_ban",
        {"apps/api/src/net.rs": "Client::builder().danger_accept_invalid_certs(true)\n"},
        "Insecure TLS/ATS bypass",
    )

    if failures:
        for f in failures:
            print(f"SELF-TEST FAIL: {f}", file=sys.stderr)
        return 1
    print("repo-guard self-test passed (21 cases).")
    return 0


def check_ci_hygiene(
    root: Path,
    tracked: list[str] | None,
    cache: FileCache,
    event_name: str,
    pr_title: str,
    errors: list[str],
) -> None:
    title = pr_title.strip()
    if event_name == "pull_request" and title and not PR_TITLE_RE.match(title):
        errors.append(f"PR title '{title}' must follow Conventional Commits.")
    try:
        import yaml  # type: ignore[import-untyped]
    except ImportError:
        errors.append("PyYAML is required for --ci YAML validation (install python3-yaml or pyyaml).")
        return
    if tracked is None:
        errors.append("repo-guard error: --ci YAML check requires a git repository.")
        return
    loader = getattr(yaml, "CSafeLoader", yaml.SafeLoader)
    for rel in tracked:
        if not rel.endswith((".yml", ".yaml")):
            continue
        raw = cache.get(rel)
        if raw is None:
            continue
        try:
            list(yaml.load_all(raw.decode("utf-8"), Loader=loader))
        except Exception as exc:
            errors.append(f"Invalid YAML in '{rel}': {exc}")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Enforce open-linklan repository guardrails.")
    parser.add_argument("--staged", action="store_true", help="Check staged files plus AGENTS.md.")
    parser.add_argument("--ci", action="store_true", help="Also run PR title and YAML syntax checks.")
    parser.add_argument("--self-test", action="store_true", help="Run negative & positive self-tests for compiled rules.")
    parser.add_argument("--pr-title", default=None, help="Optional PR title override for --ci.")
    args = parser.parse_args(argv)

    if args.self_test:
        return run_self_tests()

    root = find_root()
    cfg = load_config(root)
    exclude_re = compile_excludes(cfg["exclude_globs"])

    tracked = git_paths(root, ["ls-files", "-z"])
    if args.staged:
        staged = git_paths(root, ["diff", "--cached", "--name-only", "--diff-filter=ACM", "-z"])
        if staged is None:
            print("repo-guard error: --staged requires a git repository.", file=sys.stderr)
            return 1
        check_files = sorted(set(staged))
        all_files = sorted(set(tracked or []) | set(staged))
    else:
        all_files = sorted(set(tracked if tracked is not None else walk_repo(root)))
        check_files = all_files

    cache = FileCache(root)
    warnings: list[str] = []
    errors: list[str] = []
    check_files_single_pass(
        check_files,
        cache,
        exclude_re,
        int(cfg["warn_lines"]),
        int(cfg["max_lines"]),
        warnings,
        errors,
    )
    check_agents_md(root, all_files, cache, cfg, errors)
    check_boot_stub_intent_contract(root, all_files, cache, errors)
    check_markdown_integrity(root, all_files, cache, errors)
    check_formal_coverage(root, all_files, cache, errors)
    if args.ci:
        event_name = os.environ.get("GITHUB_EVENT_NAME", "")
        pr_title = args.pr_title if args.pr_title is not None else os.environ.get("CI_PR_TITLE") or os.environ.get("PR_TITLE", "")
        check_ci_hygiene(root, tracked, cache, event_name, pr_title, errors)

    for msg in warnings:
        print(f"WARN: {msg}", file=sys.stderr)
    for msg in errors:
        print(f"ERROR: {msg}", file=sys.stderr)
    if errors:
        return 1
    print(f"repo-guard passed ({len(check_files)} checked, {len(warnings)} warnings).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
