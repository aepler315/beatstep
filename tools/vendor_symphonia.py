#!/usr/bin/env python3
"""Rebuild vendor/ from the pinned Symphonia 0.6.1 crates in the cargo registry.

Symphonia's lossy decoders call std float functions (sin, cos, tan, atan, exp, powf, powi)
to build tables. std delegates those to the platform's libm, which can differ by an ulp
between glibc, Apple and the wasm32 libm, so MP3 and AAC decoded to different PCM on
x86 Linux and in wasm (measured in M1). This script copies the crates and routes every such
call to the pure-Rust `libm` crate pinned for the engine (04 sec 2), so decoding is
bit-identical on every target. MPL-2.0 applies to the modified files; see vendor/README.md.

Usage: python3 tools/vendor_symphonia.py   (after `cargo fetch`)
"""
import glob, os, re, shutil, sys

VERSION = "0.6.1"
CRATES = ["symphonia-core", "symphonia-bundle-mp3", "symphonia-codec-aac",
          "symphonia-codec-vorbis", "symphonia-format-ogg"]
METHODS = ["sin", "cos", "tan", "atan", "exp", "powf", "powi"]

DETMATH = '''// Added for beatstep: deterministic float functions (see vendor/README.md).
//! Float functions that give the same bits on every target, via the pure-Rust `libm` crate.

pub trait DetFloat: Sized {
    fn det_sin(self) -> Self;
    fn det_cos(self) -> Self;
    fn det_tan(self) -> Self;
    fn det_atan(self) -> Self;
    fn det_exp(self) -> Self;
    fn det_powf(self, y: Self) -> Self;
    fn det_powi(self, n: i32) -> Self;
}

macro_rules! det_impl {
    ($t:ty, $sin:path, $cos:path, $tan:path, $atan:path, $exp:path, $pow:path) => {
        impl DetFloat for $t {
            fn det_sin(self) -> Self { $sin(self) }
            fn det_cos(self) -> Self { $cos(self) }
            fn det_tan(self) -> Self { $tan(self) }
            fn det_atan(self) -> Self { $atan(self) }
            fn det_exp(self) -> Self { $exp(self) }
            fn det_powf(self, y: Self) -> Self { $pow(self, y) }
            /// Square-and-multiply over the bits of |n|, low bit first, then 1/x for n < 0.
            fn det_powi(self, n: i32) -> Self {
                let mut base = self;
                let mut e = n.unsigned_abs();
                let mut acc: Self = 1.0;
                while e > 0 {
                    if e & 1 == 1 { acc *= base; }
                    base *= base;
                    e >>= 1;
                }
                if n < 0 { 1.0 / acc } else { acc }
            }
        }
    };
}

det_impl!(f32, libm::sinf, libm::cosf, libm::tanf, libm::atanf, libm::expf, libm::powf);
det_impl!(f64, libm::sin, libm::cos, libm::tan, libm::atan, libm::exp, libm::pow);

pub fn powf32(x: f32, y: f32) -> f32 { libm::powf(x, y) }
pub fn pow64(x: f64, y: f64) -> f64 { libm::pow(x, y) }
'''

def main():
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    regs = glob.glob(os.path.expanduser("~/.cargo/registry/src/*/"))
    vend = os.path.join(root, "vendor")
    for c in CRATES:
        src = next((os.path.join(r, f"{c}-{VERSION}") for r in regs if os.path.isdir(os.path.join(r, f"{c}-{VERSION}"))), None)
        if not src:
            sys.exit(f"{c}-{VERSION} not in the cargo registry; run cargo fetch first")
        dst = os.path.join(vend, c)
        shutil.rmtree(dst, ignore_errors=True)
        shutil.copytree(src, dst)
        for junk in ["Cargo.lock", ".cargo_vcs_info.json", "Cargo.toml.orig"]:
            p = os.path.join(dst, junk)
            if os.path.exists(p):
                os.remove(p)
        is_core = c == "symphonia-core"
        imp = "use crate::detmath::DetFloat;" if is_core else "use symphonia_core::detmath::DetFloat;"
        fnpath = "crate::detmath" if is_core else "symphonia_core::detmath"
        changed = 0
        for path in glob.glob(os.path.join(dst, "src", "**", "*.rs"), recursive=True):
            s = open(path).read()
            o = s
            s = re.sub(r"\bf32::powf\(", f"{fnpath}::powf32(", s)
            s = re.sub(r"\bf64::powf\(", f"{fnpath}::pow64(", s)
            s = re.sub(r"\.(" + "|".join(METHODS) + r")\(", r".det_\1(", s)
            if s != o:
                if ".det_" in s:
                    # Put the import after the license header comment block.
                    lines = s.split("\n")
                    i = 0
                    while i < len(lines) and (lines[i].startswith("//") or lines[i].startswith("#![") or lines[i].strip() == ""):
                        i += 1
                    lines.insert(i, "#[allow(unused_imports)]\n" + imp + " // beatstep: deterministic float functions")
                    s = "\n".join(lines)
                open(path, "w").write(s)
                changed += 1
        if is_core:
            open(os.path.join(dst, "src", "detmath.rs"), "w").write(DETMATH)
            lib = os.path.join(dst, "src", "lib.rs")
            s = open(lib).read()
            s = s.replace("pub mod dsp;", "pub mod detmath;\npub mod dsp;", 1)
            open(lib, "w").write(s)
            toml = os.path.join(dst, "Cargo.toml")
            s = open(toml).read()
            s = s.replace("[dependencies.lazy_static]", '[dependencies.libm]\nversion = "=0.2.16"\n\n[dependencies.lazy_static]', 1)
            open(toml, "w").write(s)
        # Vendored code is not ours to tidy: silence rustc's dead-code lint on it (the mp3
        # bundle has a field it never reads) so our builds stay warning-free.
        toml = os.path.join(dst, "Cargo.toml")
        s = open(toml).read()
        s = s.rstrip("\n") + "\n\n[lints.rust.dead_code]\nlevel = \"allow\"\npriority = 0\n"
        open(toml, "w").write(s)
        print(f"{c}: {changed} files changed")

if __name__ == "__main__":
    main()
