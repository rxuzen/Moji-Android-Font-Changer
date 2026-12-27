#!/usr/bin/env python3
"""
Moji Engine module builder:
1. Runs FontEngine Rust tests + clippy (-D warnings) and FontLoader C11 host tests
2. Cross-compiles FontEngine for arm64-v8a, armeabi-v7a, x86_64
3. Builds & stealth-verifies FontLoader (pure C11 Zygisk) into FontEngine/module/lib/
4. Validates shell scripts & packages the unified font_engine root module ZIP into dist/
5. Optionally syncs built binaries & module ZIP into a companion app directory (--sync-app)
"""
import argparse
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FONT_ENGINE_DIR = ROOT / "engine"
FONT_LOADER_DIR = ROOT / "loader"
DIST_DIR = ROOT / "dist"
PACKAGE_MODULE = ROOT / "scripts" / "package_module.py"

RUST_TARGETS = {
    "arm64-v8a": ("aarch64-linux-android", "aarch64-linux-android29-clang"),
    "armeabi-v7a": ("armv7-linux-androideabi", "armv7a-linux-androideabi29-clang"),
    "x86_64": ("x86_64-linux-android", "x86_64-linux-android29-clang"),
}


def find_ndk() -> Path:
    for var in ("ANDROID_NDK_HOME", "ANDROID_NDK_ROOT", "NDK_HOME"):
        val = os.environ.get(var)
        if val and Path(val).is_dir():
            return Path(val)
    for c in (Path(r"C:\android\ndk"), Path(r"C:\Android\ndk")):
        if c.is_dir():
            return c
    raise RuntimeError("Android NDK not found. Set ANDROID_NDK_HOME.")


def llvm_bin_dir(ndk: Path) -> Path:
    prebuilt = ndk / "toolchains" / "llvm" / "prebuilt"
    for plat in ("windows-x86_64", "linux-x86_64", "darwin-x86_64"):
        d = prebuilt / plat / "bin"
        if d.is_dir():
            return d
    raise RuntimeError(f"NDK LLVM bin not found under {prebuilt}")


def find_cargo() -> str:
    cargo = shutil.which("cargo")
    if cargo:
        return cargo
    win_cargo = Path.home() / ".cargo" / "bin" / "cargo.exe"
    if win_cargo.is_file():
        return str(win_cargo)
    raise RuntimeError("cargo not found")


def find_vsdev_windows() -> Path | None:
    if os.name != "nt":
        return None
    for year in ("18", "2022", "2019"):
        for edition in ("Community", "BuildTools", "Professional", "Enterprise"):
            cand = Path(rf"C:\Program Files\Microsoft Visual Studio\{year}\{edition}\Common7\Tools\VsDevCmd.bat")
            if cand.is_file():
                return cand
    return None


def run(cmd: list[str] | str, cwd: Path, env: dict[str, str] | None = None, shell: bool = False) -> None:
    print(f">> {cmd}")
    res = subprocess.run(cmd, cwd=str(cwd), env=env, shell=shell)
    if res.returncode != 0:
        raise RuntimeError(f"Command failed with exit code {res.returncode}")


def run_with_vsdev_if_windows(cmd: str, cwd: Path, extra_env: dict[str, str] | None = None) -> None:
    env = os.environ.copy()
    if extra_env:
        env.update(extra_env)
    vsdev = find_vsdev_windows()
    if os.name == "nt" and vsdev and not shutil.which("link.exe"):
        wrapped = f'call "{vsdev}" -arch=x64 -no_logo && {cmd}'
        run(wrapped, cwd=cwd, env=env, shell=True)
    else:
        run(cmd, cwd=cwd, env=env, shell=True)


def run_fontloader_host_tests() -> None:
    test_src = FONT_LOADER_DIR / "tests" / "test_companion_logic.c"
    if not test_src.is_file():
        print("  (no FontLoader host test source found; skipping)")
        return
    with tempfile.TemporaryDirectory(prefix="moji_fl_test_") as tmp:
        out_bin = Path(tmp) / ("test_companion_logic.exe" if os.name == "nt" else "test_companion_logic")
        if os.name == "nt":
            run_with_vsdev_if_windows(
                f'cl /nologo /std:c11 /W4 /WX /I"{FONT_LOADER_DIR / "src"}" "{test_src}" /Fe:"{out_bin}" && "{out_bin}"',
                cwd=Path(tmp),
            )
        else:
            cc = shutil.which("clang") or shutil.which("gcc") or "cc"
            run(
                [cc, "-std=c11", "-Wall", "-Wextra", "-Werror", f"-I{FONT_LOADER_DIR / 'src'}", str(test_src), "-o", str(out_bin)],
                cwd=Path(tmp),
            )
            run([str(out_bin)], cwd=Path(tmp))


def read_module_prop(module_dir: Path) -> dict[str, str]:
    props: dict[str, str] = {}
    for line in (module_dir / "module.prop").read_text(encoding="utf-8").splitlines():
        if "=" in line:
            k, v = line.split("=", 1)
            props[k.strip()] = v.strip()
    return props


def check_shell_scripts(module_dir: Path) -> None:
    sh_bin = shutil.which("sh")
    if not sh_bin and os.name == "nt":
        git_sh = Path(r"C:\Program Files\Git\bin\sh.exe")
        if git_sh.is_file():
            sh_bin = str(git_sh)
    if not sh_bin:
        print("  (sh not found; skipping sh -n)")
        return
    for sh_file in sorted(module_dir.rglob("*.sh")):
        res = subprocess.run([sh_bin, "-n", str(sh_file)], cwd=str(module_dir), capture_output=True, text=True)
        if res.returncode != 0:
            if "NtCreateDirectoryObject" in res.stderr:
                print(f"  (msys sh blocked in restricted env; skipping sh -n for {sh_file.relative_to(ROOT)})")
                return
            print(res.stdout)
            print(res.stderr, file=sys.stderr)
            raise RuntimeError(f"sh -n failed for {sh_file}")
        print(f"  [sh -n OK] {sh_file.relative_to(ROOT)}")


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--skip-tests", action="store_true", help="Skip Rust & C host tests")
    ap.add_argument("--sync-app", type=Path, help="Optional path to Moji-App directory to sync jniLibs and module ZIP")
    args = ap.parse_args()

    ndk = find_ndk()
    llvm_bin = llvm_bin_dir(ndk)
    cargo = find_cargo()
    ext_cmd = ".cmd" if os.name == "nt" else ""
    app_dir = args.sync_app.resolve() if args.sync_app else None

    DIST_DIR.mkdir(parents=True, exist_ok=True)

    # 1. Host tests & lint
    if not args.skip_tests:
        print("=== [1/4] Running FontEngine (Rust) & FontLoader (C11) host tests ===")
        run_with_vsdev_if_windows(
            f'"{cargo}" test && "{cargo}" clippy --all-targets -- -D warnings',
            FONT_ENGINE_DIR,
        )
        run_fontloader_host_tests()

    # 2. Cross-compile FontEngine for Android ABIs
    print("=== [2/4] Cross-compiling FontEngine for Android ===")
    linker_env = {}
    for abi, (target, clang_name) in RUST_TARGETS.items():
        env_key = f"CARGO_TARGET_{target.upper().replace('-', '_')}_LINKER"
        linker_env[env_key] = str(llvm_bin / f"{clang_name}{ext_cmd}")
    target_flags = " ".join(f"--target {t}" for t, _ in RUST_TARGETS.values())
    run_with_vsdev_if_windows(f'"{cargo}" build --release {target_flags}', FONT_ENGINE_DIR, linker_env)

    for abi, (target, _) in RUST_TARGETS.items():
        src_bin = FONT_ENGINE_DIR / "target" / target / "release" / "font-engine"
        if not src_bin.is_file():
            raise RuntimeError(f"Missing compiled binary: {src_bin}")

        mod_bin = FONT_ENGINE_DIR / "module" / "bin" / abi / "font-engine"
        mod_bin.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src_bin, mod_bin)

        if app_dir and app_dir.is_dir():
            app_so = app_dir / "src" / "main" / "jniLibs" / abi / "libfontengine_cli.so"
            app_so.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(src_bin, app_so)
        print(f"  [staged] {abi}: {src_bin.stat().st_size} bytes")

    # 3. Build & stealth-verify pure C11 FontLoader directly into unified FontEngine module
    print("=== [3/4] Building & verifying FontLoader (pure C11 Zygisk) ===")
    run(
        [
            sys.executable,
            str(FONT_LOADER_DIR / "build.py"),
            "--out-dir",
            str(FONT_ENGINE_DIR / "module" / "lib"),
        ],
        cwd=FONT_LOADER_DIR,
    )

    # 4. Syntax-check shell scripts & package validated unified module ZIP
    print("=== [4/4] Validating & packaging unified font_engine module ===")
    check_shell_scripts(FONT_ENGINE_DIR / "module")

    props = read_module_prop(FONT_ENGINE_DIR / "module")
    zip_name = f"Moji-{props['version']}.zip"
    fe_zip_dist = DIST_DIR / zip_name
    run(
        [sys.executable, str(PACKAGE_MODULE), str(FONT_ENGINE_DIR / "module"), "--out", str(fe_zip_dist)],
        cwd=ROOT,
    )

    if app_dir and app_dir.is_dir():
        assets_mod_dir = app_dir / "src" / "main" / "assets" / "modules"
        assets_mod_dir.mkdir(parents=True, exist_ok=True)
        shutil.copy2(fe_zip_dist, assets_mod_dir / f"{props['id']}-{props['version']}.zip")
        print(f"  [OK] Packaged {zip_name} into dist/ and synced to {app_dir}")
    else:
        print(f"  [OK] Packaged {zip_name} into dist/")

    print("ALL DONE.")


if __name__ == "__main__":
    main()
