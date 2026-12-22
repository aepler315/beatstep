"""DET-07 / DET-08 static guards (spec 04 sec 1-2).

- libm is pinned to the exact version in the workspace manifest, and Cargo.lock agrees.
- No fused multiply-add, no std float transcendental calls outside dmath, no fast-math intrinsics.
- No target-feature flags that enable FMA or relaxed SIMD in cargo config.
Exit status 1 on any violation.
"""
import glob
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PINNED_LIBM = "0.2.16"

fails = []

manifest = open(os.path.join(ROOT, "Cargo.toml")).read()
if 'libm = "=%s"' % PINNED_LIBM not in manifest:
    fails.append("Cargo.toml: libm must be pinned as \"=%s\" (bump ING_VERSION/BEAT_VERSION when changing it)" % PINNED_LIBM)
lock_path = os.path.join(ROOT, "Cargo.lock")
if os.path.exists(lock_path):
    lock = open(lock_path).read()
    versions = re.findall(r'name = "libm"\nversion = "([^"]+)"', lock)
    if versions and set(versions) != {PINNED_LIBM}:
        fails.append("Cargo.lock: libm versions %s, expected only %s" % (versions, PINNED_LIBM))

banned = [
    (re.compile(r"\.mul_add\("), "mul_add (fused multiply-add) is forbidden"),
    (re.compile(r"\bfadd_fast\b|\bfmul_fast\b|\bfsub_fast\b|\bfdiv_fast\b"), "fast-math intrinsics are forbidden"),
    (re.compile(r"\.(sin|cos|tan|exp|exp2|ln|log|log2|log10|powf|powi|atan2|asin|acos|atan|sinh|cosh|tanh|cbrt|hypot)\("),
     "std float transcendental; use mpe_core::dmath"),
    (re.compile(r"\bf(32|64)::(sin|cos|exp|ln|log10|powf|atan2)\b"), "std float transcendental; use mpe_core::dmath"),
]
# Our crates, plus the vendored symphonia decoders (patched by tools/vendor_symphonia.py to
# call libm; this catches a re-vendor that forgot the patch).
sources = glob.glob(os.path.join(ROOT, "crates", "**", "*.rs"), recursive=True)
sources += glob.glob(os.path.join(ROOT, "vendor", "**", "*.rs"), recursive=True)
allowed = {os.path.join("crates", "mpe-core", "src", "dmath.rs"),
           os.path.join("vendor", "symphonia-core", "src", "detmath.rs")}
for path in sorted(sources):
    rel = os.path.relpath(path, ROOT)
    if rel in allowed:
        continue
    for n, line in enumerate(open(path, encoding="utf-8"), 1):
        code = line.split("//", 1)[0]
        for rx, msg in banned:
            if rx.search(code):
                fails.append("%s:%d: %s" % (rel, n, msg))

for cfg in glob.glob(os.path.join(ROOT, ".cargo", "*.toml")):
    text = open(cfg).read()
    if re.search(r"\+fma|relaxed-simd|fast-math", text):
        fails.append("%s: FMA / relaxed-simd / fast-math flags are forbidden" % os.path.relpath(cfg, ROOT))
if re.search(r"\+fma|relaxed-simd", os.environ.get("RUSTFLAGS", "")):
    fails.append("RUSTFLAGS enables FMA or relaxed-simd")

for f in fails:
    print("FAIL", f)
print("determinism rules: %s" % ("FAIL" if fails else "ok"))
sys.exit(1 if fails else 0)
