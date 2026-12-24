#!/usr/bin/env python3
"""Fail if a package-lock.json npm dependency is not under an allowed permissive license."""

from __future__ import annotations

import json
import os
import sys

ALLOWED = {
    "MIT",
    "Apache-2.0",
    "Apache-2.0 WITH LLVM-exception",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "Zlib",
    "Unicode-3.0",
    "CC0-1.0",
    "BSL-1.0",
    "MPL-2.0",
    "Unlicense",
    "0BSD",
    "MIT-0",
    "CDLA-Permissive-2.0",
}

FORBIDDEN_MARKERS = ("GPL", "AGPL", "LGPL", "SSPL", "EUPL", "OSL", "CPAL")


def license_tokens(expr: str) -> list[str]:
    cleaned = (
        expr.replace("(", " ")
        .replace(")", " ")
        .replace("/", " OR ")
        .replace(",", " OR ")
    )
    parts: list[str] = []
    for chunk in cleaned.replace(" AND ", " OR ").split(" OR "):
        token = " ".join(chunk.split())
        if token:
            parts.append(token)
    return parts


def is_allowed(expr: str) -> bool:
    tokens = license_tokens(expr)
    if not tokens:
        return False
    if " AND " in expr.replace("/", " OR "):
        return all(token in ALLOWED for token in tokens)
    return any(token in ALLOWED for token in tokens)


def package_name(lock_path: str) -> str:
    if lock_path.startswith("node_modules/"):
        return lock_path[len("node_modules/") :]
    return lock_path


def main() -> int:
    root = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
    lock_path = os.path.join(root, "package-lock.json")
    with open(lock_path, encoding="utf-8") as handle:
        lock = json.load(handle)
    failures: list[str] = []
    checked = 0
    for path, info in lock.get("packages", {}).items():
        if path == "":
            continue
        name = info.get("name") or package_name(path)
        version = info.get("version") or "?"
        expr = str(info.get("license") or "")
        checked += 1
        upper = expr.upper()
        forbidden = any(marker in upper for marker in FORBIDDEN_MARKERS) and not is_allowed(expr)
        if not expr or not is_allowed(expr) or forbidden:
            failures.append(f"{name}@{version}: {expr or 'MISSING LICENSE'}")
    if failures:
        print("npm license check failed:", file=sys.stderr)
        for row in failures:
            print(f"  {row}", file=sys.stderr)
        return 1
    print(f"npm license check passed ({checked} packages)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
