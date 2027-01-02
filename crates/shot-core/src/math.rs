//! Shared pure `#![no_std]` floating-point math helpers (zero `libm` / `std` dependency).

#[inline]
pub(crate) fn sqrt_f32(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut y = f32::from_bits((x.to_bits() >> 1) + 0x1FC0_0000);
    y = 0.5 * (y + x / y);
    y = 0.5 * (y + x / y);
    y = 0.5 * (y + x / y);
    y
}

#[inline]
pub(crate) fn floor_i32(v: f32) -> i32 {
    let i = v as i32;
    if (i as f32) > v {
        i - 1
    } else {
        i
    }
}

#[inline]
pub(crate) fn ceil_i32(v: f32) -> i32 {
    let i = v as i32;
    if (i as f32) < v {
        i + 1
    } else {
        i
    }
}

#[inline]
pub(crate) fn round_i32(v: f32) -> i32 {
    if v >= 0.0 {
        (v + 0.5) as i32
    } else {
        (v - 0.5) as i32
    }
}

/// Returns `(sin(deg), cos(deg))` for any angle in degrees using a 7th-order Taylor polynomial.
#[inline]
pub(crate) fn sin_cos_deg(deg: f32) -> (f32, f32) {
    let mut d = deg % 360.0;
    if d < -180.0 {
        d += 360.0;
    } else if d > 180.0 {
        d -= 360.0;
    }
    let cos_sign = if d > 90.0 {
        d = 180.0 - d;
        -1.0
    } else if d < -90.0 {
        d = -180.0 - d;
        -1.0
    } else {
        1.0
    };
    let r = d * (core::f32::consts::PI / 180.0);
    let r2 = r * r;
    let s = r * (1.0 - r2 * (1.0 / 6.0 - r2 * (1.0 / 120.0 - r2 * (1.0 / 5040.0))));
    let c = cos_sign * (1.0 - r2 * (0.5 - r2 * (1.0 / 24.0 - r2 * (1.0 / 720.0))));
    (s, c)
}

