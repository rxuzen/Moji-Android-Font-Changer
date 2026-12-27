#!/usr/bin/env python3
"""Validate an Android root module folder and package it as a clean ZIP. Standard library only."""
import argparse
import re
import sys
import zipfile
from pathlib import Path

REQUIRED = ("id", "name", "version", "versionCode", "author", "description")
TEXT_NAMES = {"module.prop", "system.prop", "sepolicy.rule"}
SKIP = {".git", ".DS_Store", "Thumbs.db", "desktop.ini", "META-INF"}
FORBIDDEN_RUNTIME_FILES = {"disable", "remove", "update", "skip_mount", "module.log"}


def check(root: Path) -> tuple[list[str], dict[str, str]]:
    errors: list[str] = []
    props: dict[str, str] = {}
    prop = root / "module.prop"
    if not prop.is_file():
        return ["module.prop is missing"], props
    for line in prop.read_text("utf-8", errors="replace").splitlines():
        if "=" in line:
            key, value = line.split("=", 1)
            props[key.strip()] = value.strip()
    errors += [f"module.prop: '{k}' is missing" for k in REQUIRED if not props.get(k)]
    if not re.fullmatch(r"[a-zA-Z][a-zA-Z0-9._-]+", props.get("id", "")):
        errors.append("module.prop: invalid id")
    if not re.fullmatch(r"[0-9]+", props.get("versionCode", "")):
        errors.append("module.prop: versionCode must be an integer")
    if re.search(r'[\\/:*?"<>|]', props.get("version", "")):
        errors.append("module.prop: version has characters not allowed in file names")

    for forbidden in sorted(FORBIDDEN_RUNTIME_FILES):
        if (root / forbidden).exists():
            errors.append(f"{forbidden}: runtime marker/log file must not be packaged in module")

    for path in root.rglob("*"):
        if not path.is_file() or not (path.suffix == ".sh" or path.name in TEXT_NAMES):
            continue
        data, name = path.read_bytes(), path.relative_to(root).as_posix()
        if b"\r" in data:
            errors.append(f"{name}: has CRLF/CR line endings, save as LF")
        if data.startswith(b"\xef\xbb\xbf"):
            errors.append(f"{name}: has a UTF-8 BOM, save without it")
        if path.suffix != ".sh":
            continue
        code = "\n".join(
            l for l in data.decode("utf-8", "replace").splitlines()
            if not l.lstrip().startswith("#")
        )
        if name == "post-fs-data.sh" and re.search(r"(?<![\w-])setprop\b", code):
            errors.append(f"{name}: setprop deadlocks boot, use resetprop -n")
        if name == "customize.sh" and re.search(r"(^|[;&|{]\s*)exit\b", code, re.M):
            errors.append(f"{name}: use abort, not exit")
        if re.search(r"setenforce\s+0|chmod\s+(-R\s+)?0?777|\bdd\s+[^\n]*of=/dev/block", code):
            errors.append(f"{name}: contains a dangerous command")

    if (root / "install.sh").exists():
        errors.append("install.sh is a reserved legacy name, use customize.sh")
    return errors, props


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("folder", type=Path)
    ap.add_argument("--out", type=Path, help="Optional explicit output ZIP path")
    ap.add_argument("--recovery", type=Path, help="Magisk module_installer.sh, for TWRP")
    args = ap.parse_args()

    root = args.folder.resolve()
    errors, props = check(root)
    if errors:
        print("\n".join("ERROR: " + e for e in errors))
        sys.exit(1)

    out = args.out.resolve() if args.out else (root.parent / f"{props['id']}-{props['version']}.zip")
    out.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for path in sorted(root.rglob("*")):
            rel = path.relative_to(root)
            if path.is_file() and path.suffix != ".zip" and not SKIP & set(rel.parts):
                z.write(path, rel.as_posix())
        if args.recovery:
            base = "META-INF/com/google/android/"
            z.writestr(base + "update-binary", args.recovery.read_bytes().replace(b"\r\n", b"\n"))
            z.writestr(base + "updater-script", "#MAGISK\n")
    print(f"OK: {out}")


if __name__ == "__main__":
    main()
