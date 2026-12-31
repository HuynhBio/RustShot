//! Zero-allocation ASCII integer formatting helpers.
//!
//! Avoids pulling `core::fmt` machinery into release binaries.

/// Formats a `u64` in base-10 into `buf` and returns the written ASCII slice.
pub fn format_u64(mut value: u64, buf: &mut [u8; 20]) -> &[u8] {
    if value == 0 {
        buf[19] = b'0';
        return &buf[19..20];
    }
    let mut pos = 20usize;
    while value > 0 {
        pos -= 1;
        buf[pos] = b'0' + (value % 10) as u8;
        value /= 10;
    }
    &buf[pos..20]
}

/// Formats an `i32` in base-10 into `buf` and returns the written ASCII slice.
pub fn format_i32(value: i32, buf: &mut [u8; 12]) -> &[u8] {
    let neg = value < 0;
    let mut abs = value.unsigned_abs();
    if abs == 0 {
        buf[11] = b'0';
        return &buf[11..12];
    }
    let mut pos = 12usize;
    while abs > 0 {
        pos -= 1;
        buf[pos] = b'0' + (abs % 10) as u8;
        abs /= 10;
    }
    if neg {
        pos -= 1;
        buf[pos] = b'-';
    }
    &buf[pos..12]
}

/// Parses an ASCII base-10 `u32` without `core::str::FromStr` / `core::fmt`.
pub fn parse_u32_ascii(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() {
        return None;
    }
    let mut acc: u32 = 0;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        acc = acc.checked_mul(10)?.checked_add((b - b'0') as u32)?;
    }
    Some(acc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_u64_values() {
        let mut buf = [0u8; 20];
        assert_eq!(format_u64(0, &mut buf), b"0");
        assert_eq!(format_u64(42, &mut buf), b"42");
        assert_eq!(format_u64(u64::MAX, &mut buf), b"18446744073709551615");
    }

    #[test]
    fn formats_i32_values() {
        let mut buf = [0u8; 12];
        assert_eq!(format_i32(0, &mut buf), b"0");
        assert_eq!(format_i32(-1, &mut buf), b"-1");
        assert_eq!(format_i32(i32::MIN, &mut buf), b"-2147483648");
        assert_eq!(format_i32(i32::MAX, &mut buf), b"2147483647");
    }

    #[test]
    fn parses_u32_ascii() {
        assert_eq!(parse_u32_ascii(b"0"), Some(0));
        assert_eq!(parse_u32_ascii(b"1500"), Some(1500));
        assert_eq!(parse_u32_ascii(b""), None);
        assert_eq!(parse_u32_ascii(b"-5"), None);
        assert_eq!(parse_u32_ascii(b"999999999999"), None);
    }
}

