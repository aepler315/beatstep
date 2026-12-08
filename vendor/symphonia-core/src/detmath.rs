// Added for beatstep: deterministic float functions (see vendor/README.md).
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
