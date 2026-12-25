"""Build ACECM.exe, the one file that ships.

    python build.py [--out folder]        (default dist/)
    python build.py --quick --out folder  a build to try: three times as fast,
                                          2 MB bigger, never the one that ships

It runs cargo in native/ and checks the result. The UI, the catalogs, the
converter and evoview ride inside the exe (native/build.rs puts them there).
No Kunos binary or content goes in: ACECM manages the user's own install.
"""
import argparse
import json
import os
import re
import shutil
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TOOLS = os.path.join(HERE, "tools")
DIST = os.path.join(HERE, "dist")


def sign(exe):
    """Authenticode-sign the build, when a certificate is configured.

    ⚠ This is the ONLY real fix for "Windows protected your PC". An unsigned
    exe has no publisher, so SmartScreen has nothing to build reputation
    against and every release starts from zero - which is why people are
    bouncing off the download. An icon and clean metadata help it look like a
    product; only a signature makes Windows treat it as one.

    Opt-in, so a machine without a certificate still builds:
        ACECM_SIGN_PFX   path to a .pfx / .p12
        ACECM_SIGN_PASS  its password (optional)
      or
        ACECM_SIGN_SHA1  thumbprint of a cert already in the user's store
    """
    pfx = os.environ.get("ACECM_SIGN_PFX", "").strip()
    sha1 = os.environ.get("ACECM_SIGN_SHA1", "").strip()
    if not pfx and not sha1:
        print("  ! unsigned - users will see a SmartScreen warning. Set "
              "ACECM_SIGN_PFX or ACECM_SIGN_SHA1 to sign.")
        return False
    tool = _signtool()
    if not tool:
        print("  ! signtool.exe not found (install the Windows SDK) - "
              "shipping unsigned")
        return False
    cmd = [tool, "sign", "/fd", "SHA256",
           # ⚠ Timestamp, always. Without it every signature expires with the
           # certificate and old releases start warning again years later.
           "/tr", "http://timestamp.digicert.com", "/td", "SHA256"]
    if pfx:
        cmd += ["/f", pfx]
        if os.environ.get("ACECM_SIGN_PASS"):
            cmd += ["/p", os.environ["ACECM_SIGN_PASS"]]
    else:
        cmd += ["/sha1", sha1]
    cmd.append(exe)
    r = subprocess.run(cmd, capture_output=True, text=True)
    if r.returncode == 0:
        print("  signed and timestamped")
        return True
    # never print the command: it can carry the certificate password
    print(f"  ! signing failed: {(r.stderr or r.stdout).strip()[:200]}")
    return False


def _signtool():
    """Newest signtool.exe from the Windows SDK, or None."""
    roots = [r"C:\Program Files (x86)\Windows Kits\10\bin",
             r"C:\Program Files\Windows Kits\10\bin"]
    found = []
    for root in roots:
        if not os.path.isdir(root):
            continue
        for dirpath, _dirs, files in os.walk(root):
            if "signtool.exe" in files and "x64" in dirpath:
                found.append(os.path.join(dirpath, "signtool.exe"))
    return sorted(found)[-1] if found else None


def _versions():
    """(native/Cargo.toml, native/tauri.conf.json)."""
    cargo = open(os.path.join(HERE, "native", "Cargo.toml"), encoding="utf-8").read()
    conf = json.load(open(os.path.join(HERE, "native", "tauri.conf.json"), encoding="utf-8"))
    return re.search(r'(?m)^version\s*=\s*"([^"]+)"', cargo).group(1), conf.get("version", "")


def build(out_dir, quick=False):
    """⚠ The two version numbers must agree. The updater compares the release
    tag with the version COMPILED INTO the exe (Cargo.toml); an exe that still
    says the old number offers itself as an update forever.
    """
    cargo, conf = _versions()
    if cargo != conf:
        print(f"version mismatch: native/Cargo.toml={cargo} "
              f"native/tauri.conf.json={conf} - set both to the release")
        return 1
    native = os.path.join(HERE, "native")
    env = dict(os.environ)
    # ⚠ never saturate the build machine: two compile jobs
    env.setdefault("CARGO_BUILD_JOBS", "2")
    # ⚠ cargo writes the source path of every crate into the panic messages,
    # and with it the name of the Windows account that built the exe: 1.11.0
    # and before carry it hundreds of times. ACECM's own crates get the flags
    # here, the converter (its own cargo run) through ACECM_REMAP (build.rs)
    home = os.environ.get("CARGO_HOME") or os.path.join(os.path.expanduser("~"), ".cargo")
    roots = {subprocess.run(["rustc", "--print", "sysroot"], cwd=d, capture_output=True, text=True).stdout.strip()
             for d in (native, os.path.join(HERE, "converter"))} - {""}
    remap = [(os.path.join(home, "registry", "src"), "crates"), (home, "cargo"), (HERE, "acecm")]
    remap += [(r, "rust") for r in sorted(roots)] + [(os.path.expanduser("~"), "home")]
    remap.reverse()      # (rustc takes the LAST one that fits)
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(f"--remap-path-prefix={a}={b}" for a, b in remap)
    env["ACECM_REMAP"] = "|".join(f"{a}={b}" for a, b in remap)
    for v in ("CFLAGS", "CXXFLAGS"):
        env[v] = env.get(v, "") + "".join(f" -ffile-prefix-map={p}=home" for p in
                                          (os.path.expanduser("~"), os.path.expanduser("~").replace("\\", "/")))
        # (Microsoft's compiler, for the converter: an assert of meshoptimizer
        # keeps its file name, as wide text)
        env[v + "_x86_64_pc_windows_msvc"] = "/d1trimfile:" + os.path.join(home, "registry", "src") + os.sep
    meta = subprocess.run(["cargo", "metadata", "--format-version", "1", "--no-deps"],
                          cwd=native, capture_output=True, text=True, env=env)
    target = json.loads(meta.stdout)["target_directory"]
    if quick:
        # (a folder of its own: with other settings cargo starts from nothing)
        target += "-quick"
        env.update(CARGO_TARGET_DIR=target, CARGO_PROFILE_RELEASE_LTO="thin", CARGO_PROFILE_RELEASE_CODEGEN_UNITS="16")
    print(f"cargo build --release (v{cargo}) ...")
    r = subprocess.run(["cargo", "build", "--release", "--bin", "acecm"], cwd=native, env=env)
    if r.returncode:
        return r.returncode
    built = os.path.join(target, "release", "acecm.exe")
    # the exe itself and what is packed inside it
    me = os.path.basename(os.path.expanduser("~")).lower().encode()
    for f in (built, os.path.join(target, "converter", "release", "aceconv.exe"),
              os.path.join(HERE, "tools", "evoview.exe")):
        d = open(f, "rb").read().lower()
        n = sum(d.count(b"users" + s + me) for s in (b"\\", b"/", b"\\\\")) + \
            d.count(("users\\" + me.decode()).encode("utf-16-le"))
        if n:
            print(f"STOPPED: {f} names the account that built it, {n} times")
            return 1
        print(f"  no account name in {os.path.basename(f)}")
    os.makedirs(out_dir, exist_ok=True)
    exe = os.path.join(out_dir, "ACECM.exe")
    # ⚠ the checksum, signature and zip beside it belong to the PREVIOUS exe:
    # left there, they would ship with this one and every update would fail
    # verification
    for stale in (exe + ".sha256", exe + ".sig", os.path.join(out_dir, "ACECM.zip")):
        if os.path.isfile(stale):
            os.remove(stale)
            print(f"  removed stale {os.path.basename(stale)}")
    shutil.copy2(built, exe)
    mb = os.path.getsize(exe) / 1024 / 1024
    print(f"\nOK  {exe}  ({mb:.1f} MB)")
    sign(exe)
    return 0


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--native", action="store_true", help="(the only build there is; kept for old scripts)")
    ap.add_argument("--out", default=DIST, help="output folder")
    ap.add_argument("--quick", action="store_true", help="a faster build for a test; needs --out")
    a = ap.parse_args()
    if a.quick and os.path.abspath(a.out) == DIST:
        sys.exit("a quick build does not go to dist/: name a folder with --out")
    sys.exit(build(a.out, a.quick))
