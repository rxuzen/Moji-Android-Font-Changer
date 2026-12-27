#!/usr/bin/env python3
"""Cross-compile Moji FontLoader (pure C11 Zygisk) for all 4 ABIs using Android NDK."""
import argparse
import hashlib
import os
import subprocess
import sys
from pathlib import Path

ABIS = {
    "arm64-v8a":   "aarch64-linux-android31-clang",
    "armeabi-v7a": "armv7a-linux-androideabi31-clang",
    "x86_64":      "x86_64-linux-android31-clang",
    "x86":         "i686-linux-android31-clang",
}

EXPECTED_EXPORTS = {"zygisk_companion_entry", "zygisk_module_entry"}
ALLOWED_NEEDED = {"libc.so", "liblog.so", "libdl.so", "libm.so"}
FORBIDDEN_APP_STRINGS = (b"font not readable before umount",)


def find_ndk() -> Path:
    for var in ("ANDROID_NDK_HOME", "ANDROID_NDK_ROOT", "NDK_HOME"):
        val = os.environ.get(var)
        if val and Path(val).is_dir():
            return Path(val)
    for candidate in (Path(r"C:\android\ndk"), Path(r"C:\Android\ndk")):
        if candidate.is_dir():
            return candidate
    raise RuntimeError("Android NDK not found. Set ANDROID_NDK_HOME.")


def host_llvm_bin(ndk: Path) -> Path:
    prebuilt = ndk / "toolchains" / "llvm" / "prebuilt"
    for plat in ("windows-x86_64", "linux-x86_64", "darwin-x86_64"):
        d = prebuilt / plat / "bin"
        if d.is_dir():
            return d
    raise RuntimeError(f"Unsupported NDK prebuilt directory under {prebuilt}")


def run(cmd: list[str]) -> str:
    res = subprocess.run(cmd, text=True, capture_output=True)
    if res.returncode != 0:
        print(res.stdout)
        print(res.stderr, file=sys.stderr)
        raise RuntimeError(f"Command failed ({res.returncode}): {' '.join(cmd)}")
    return res.stdout


def verify_stealth_elf(llvm_bin: Path, so_path: Path, abi: str) -> None:
    ext = ".exe" if os.name == "nt" else ""
    nm = str(llvm_bin / f"llvm-nm{ext}")
    readelf = str(llvm_bin / f"llvm-readelf{ext}")

    # 1. Verify ONLY the 2 Zygisk entry symbols are exported
    nm_out = run([nm, "-D", "--defined-only", str(so_path)])
    exported = set()
    for line in nm_out.splitlines():
        parts = line.strip().split()
        if len(parts) >= 3:
            exported.add(parts[2])
    if exported != EXPECTED_EXPORTS:
        raise RuntimeError(
            f"{abi}: unexpected exported symbols {sorted(exported)} (expected {sorted(EXPECTED_EXPORTS)})"
        )

    # 2. Verify zero libc++/libstdc++ dependencies
    dyn_out = run([readelf, "-d", str(so_path)])
    needed = set()
    for line in dyn_out.splitlines():
        if "(NEEDED)" in line and "[" in line and "]" in line:
            lib = line.split("[", 1)[1].split("]", 1)[0]
            needed.add(lib)
    disallowed = needed - ALLOWED_NEEDED
    if disallowed:
        raise RuntimeError(f"{abi}: disallowed dynamic dependencies {sorted(disallowed)}")

    # 3. Verify 16KB ELF LOAD segment alignment (Android 15/16+)
    ph_out = run([readelf, "-l", str(so_path)])
    load_aligns = []
    lines = ph_out.splitlines()
    for i, line in enumerate(lines):
        if line.strip().startswith("LOAD "):
            tokens = line.split()
            align = (
                tokens[-1]
                if tokens[-1].startswith("0x")
                else (lines[i + 1].split()[-1] if i + 1 < len(lines) else "")
            )
            load_aligns.append(align)
    if not load_aligns:
        raise RuntimeError(f"{abi}: no LOAD segments found")
    for align in load_aligns:
        if int(align, 16) < 0x4000:
            raise RuntimeError(f"{abi}: LOAD segment alignment {align} < 0x4000 (16KB)")

    # 4. Verify no app-side debug log strings leaked into release binary
    raw_bytes = so_path.read_bytes()
    for forbidden in FORBIDDEN_APP_STRINGS:
        if forbidden in raw_bytes:
            raise RuntimeError(f"{abi}: forbidden debug string found in release ELF: {forbidden!r}")

    print(
        f"  [OK] {abi}: {so_path.stat().st_size} bytes | "
        f"exports={sorted(exported)} | needed={sorted(needed)} | align={load_aligns}"
    )


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument(
        "--out-dir",
        type=Path,
        default=None,
        help="Output base directory for <abi>/libfontloader.so (default: FontEngine/module/lib)",
    )
    args = ap.parse_args()

    root = Path(__file__).resolve().parent
    ndk = find_ndk()
    llvm_bin = host_llvm_bin(ndk)
    ext_cmd = ".cmd" if os.name == "nt" else ""
    ext_exe = ".exe" if os.name == "nt" else ""
    strip = str(llvm_bin / f"llvm-strip{ext_exe}")

    src_loader = str(root / "src" / "loader.c")
    src_companion = str(root / "src" / "companion.c")
    exports_map = str(root / "exports.map")
    out_base = (
        args.out_dir.resolve()
        if args.out_dir
        else (root.parent / "FontEngine" / "module" / "lib")
    )

    print(f"Building FontLoader with NDK at {ndk} -> {out_base}...")
    for abi, compiler_name in ABIS.items():
        cc = str(llvm_bin / f"{compiler_name}{ext_cmd}")
        abi_dir = out_base / abi
        abi_dir.mkdir(parents=True, exist_ok=True)
        so_path = abi_dir / "libfontloader.so"

        cmd = [
            cc,
            "-std=c11",
            "-Os",
            "-flto",
            "-fPIC",
            "-shared",
            "-fvisibility=hidden",
            "-fno-unwind-tables",
            "-fno-asynchronous-unwind-tables",
            "-Wall",
            "-Wextra",
            "-Werror",
            src_loader,
            src_companion,
            f"-Wl,--gc-sections,-z,max-page-size=16384,--version-script={exports_map}",
            "-llog",
            "-o",
            str(so_path),
        ]
        run(cmd)
        run([strip, "--strip-all", str(so_path)])

        digest = hashlib.sha256(so_path.read_bytes()).hexdigest()
        (abi_dir / "libfontloader.so.sha256sum").write_text(
            f"{digest}\n", encoding="utf-8", newline="\n"
        )

        verify_stealth_elf(llvm_bin, so_path, abi)

    print("FontLoader build + stealth verification complete.")


if __name__ == "__main__":
    main()
