//! Zero-dependency `#![no_std]` + `alloc` GIF89a + LZW encoder (`record.md` Milestone 1A).
//!
//! - Uses a fixed 256-color Global Color Table (6×6×6 RGB cube + 40 grayscale steps)
//!   for O(1) per-pixel quantization with zero floating-point math.
//! - Encodes only the changed bounding box (frame delta) between consecutive frames
//!   to keep `.gif` files compact.
//! - Implements standard variable-width LZW (9..=12 bits, Clear=256, EOI=257) with
//!   automatic table resets and 255-byte sub-block packing.

use alloc::vec;
use alloc::vec::Vec;

const LZW_MIN_CODE_SIZE: u8 = 8;
const CLEAR_CODE: u16 = 256;
const EOI_CODE: u16 = 257;
const FIRST_FREE_CODE: u16 = 258;
const MAX_TABLE_SIZE: usize = 4096;
const LZW_HASH_SIZE: usize = 8192;

/// Streaming GIF89a encoder that writes compressed LZW sub-blocks directly into an output `Vec<u8>`.
pub struct GifEncoder {
    width: u16,
    height: u16,
    out: Vec<u8>,
    prev_indices: Vec<u8>,
    curr_indices: Vec<u8>,
    lzw_keys: Vec<u32>,
    lzw_vals: Vec<u16>,
    frame_count: u32,
    finished: bool,
}

impl GifEncoder {
    /// Creates a new GIF89a encoder for frames of size `width × height` (clamped to `u16::MAX`).
    #[must_use]
    pub fn new(width: u16, height: u16) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        let mut out = Vec::with_capacity(16 * 1024);

        // 1. GIF89a Header
        out.extend_from_slice(b"GIF89a");

        // 2. Logical Screen Descriptor (7 bytes)
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&h.to_le_bytes());
        // Packed: Global Color Table Flag (1) | Color Res (7 = 8-bit) | Sort (0) | Size (7 = 256)
        out.push(0xF7);
        out.push(0); // Background color index
        out.push(0); // Pixel aspect ratio

        // 3. Global Color Table (256 × 3 = 768 bytes)
        write_global_palette(&mut out);

        // 4. NETSCAPE2.0 Application Extension for infinite looping
        out.extend_from_slice(&[
            0x21, 0xFF, 0x0B, b'N', b'E', b'T', b'S', b'C', b'A', b'P', b'E', b'2', b'.', b'0',
            0x03, 0x01, 0x00, 0x00, 0x00,
        ]);

        let total = (w as usize).saturating_mul(h as usize);
        Self {
            width: w,
            height: h,
            out,
            prev_indices: Vec::new(),
            curr_indices: vec![0u8; total],
            lzw_keys: vec![0u32; LZW_HASH_SIZE],
            lzw_vals: vec![0u16; LZW_HASH_SIZE],
            frame_count: 0,
            finished: false,
        }
    }

    #[inline]
    #[must_use]
    pub const fn frame_count(&self) -> u32 {
        self.frame_count
    }

    /// Quantizes and appends one BGRA8888 frame (`pixels.len() >= width * height`)
    /// with frame duration `delay_cs` (in 1/100th of a second, e.g. `7` ≈ 15 FPS).
    pub fn push_frame_bgra(&mut self, pixels: &[u32], delay_cs: u16) {
        if self.finished {
            return;
        }
        let w = self.width as usize;
        let h = self.height as usize;
        let total = w * h;
        if pixels.len() < total {
            return;
        }

        // Single-pass quantization + delta bounding box tracking against previous frame.
        let (x0, y0, x1, y1) = if self.prev_indices.len() == total {
            let mut min_x = w;
            let mut min_y = h;
            let mut max_x = 0usize;
            let mut max_y = 0usize;
            for y in 0..h {
                let row_off = y * w;
                for x in 0..w {
                    let idx = row_off + x;
                    let q = quantize_bgra(pixels[idx]);
                    self.curr_indices[idx] = q;
                    if q != self.prev_indices[idx] {
                        if x < min_x {
                            min_x = x;
                        }
                        if x > max_x {
                            max_x = x;
                        }
                        if y < min_y {
                            min_y = y;
                        }
                        if y > max_y {
                            max_y = y;
                        }
                    }
                }
            }
            if min_x > max_x || min_y > max_y {
                // Frame is identical to previous frame: emit a tiny 1×1 delta at (0,0) to preserve timing.
                (0, 0, 0, 0)
            } else {
                (min_x, min_y, max_x, max_y)
            }
        } else {
            for (dst, &px) in self.curr_indices.iter_mut().zip(pixels[..total].iter()) {
                *dst = quantize_bgra(px);
            }
            self.prev_indices.resize(total, 0);
            (0, 0, w - 1, h - 1)
        };

        let sub_w = (x1 - x0 + 1) as u16;
        let sub_h = (y1 - y0 + 1) as u16;

        // Graphic Control Extension (8 bytes)
        let delay = delay_cs.max(2);
        self.out.extend_from_slice(&[
            0x21,
            0xF9,
            0x04,
            0x04, // Disposal method = 1 (do not dispose), no transparency
            (delay & 0xFF) as u8,
            (delay >> 8) as u8,
            0x00,
            0x00,
        ]);

        // Image Descriptor (10 bytes)
        self.out.push(0x2C);
        self.out.extend_from_slice(&(x0 as u16).to_le_bytes());
        self.out.extend_from_slice(&(y0 as u16).to_le_bytes());
        self.out.extend_from_slice(&sub_w.to_le_bytes());
        self.out.extend_from_slice(&sub_h.to_le_bytes());
        self.out.push(0x00); // No local color table, non-interlaced

        // LZW Minimum Code Size + compressed sub-blocks (reusing pre-allocated hash table)
        self.out.push(LZW_MIN_CODE_SIZE);
        lzw_encode_subrect(
            &self.curr_indices,
            w,
            x0,
            y0,
            sub_w as usize,
            sub_h as usize,
            &mut self.lzw_keys,
            &mut self.lzw_vals,
            &mut self.out,
        );

        // O(1) buffer swap instead of full-frame `memcpy`.
        core::mem::swap(&mut self.prev_indices, &mut self.curr_indices);
        self.frame_count = self.frame_count.saturating_add(1);
    }

    /// Finalizes the GIF stream (writes trailer `0x3B`) and returns the encoded bytes.
    #[must_use]
    pub fn finish(mut self) -> Vec<u8> {
        if !self.finished {
            self.out.push(0x3B);
            self.finished = true;
        }
        self.out
    }
}

/// Writes the fixed 256-entry Global Color Table:
/// - `0..216`: 6×6×6 RGB color cube (`0, 51, 102, 153, 204, 255`)
/// - `216..256`: 40 evenly-spaced grayscale levels (`6..249`) for smooth UI text/shadows.
fn write_global_palette(out: &mut Vec<u8>) {
    for r in 0..6u8 {
        for g in 0..6u8 {
            for b in 0..6u8 {
                out.push(r * 51);
                out.push(g * 51);
                out.push(b * 51);
            }
        }
    }
    for i in 0..40u32 {
        let gray = ((i * 243) / 39 + 6) as u8;
        out.push(gray);
        out.push(gray);
        out.push(gray);
    }
}

/// Fast O(1) integer BGRA8888 → 256-color palette index quantizer.
#[inline]
#[must_use]
pub const fn quantize_bgra(px: u32) -> u8 {
    let b = (px & 0xFF) as i32;
    let g = ((px >> 8) & 0xFF) as i32;
    let r = ((px >> 16) & 0xFF) as i32;

    // Near-neutral grayscale pixels map to the 40-step grayscale ramp (indices 216..255)
    // unless very close to pure black/white (indices 0 / 215).
    let max_c = if r >= g && r >= b {
        r
    } else if g >= b {
        g
    } else {
        b
    };
    let min_c = if r <= g && r <= b {
        r
    } else if g <= b {
        g
    } else {
        b
    };
    if max_c - min_c <= 8 && max_c > 5 && min_c < 250 {
        let luma = (r + g + b) / 3;
        let idx = ((luma - 6) * 39 + 121) / 243;
        let clamped = if idx < 0 {
            0
        } else if idx > 39 {
            39
        } else {
            idx
        };
        return (216 + clamped) as u8;
    }

    let rq = (r * 5 + 127) / 255;
    let gq = (g * 5 + 127) / 255;
    let bq = (b * 5 + 127) / 255;
    (rq * 36 + gq * 6 + bq) as u8
}

/// Open-addressed hash table LZW encoder for a rectangular sub-region (no `std::collections`).
#[allow(clippy::too_many_arguments)]
fn lzw_encode_subrect(
    indices: &[u8],
    stride: usize,
    x0: usize,
    y0: usize,
    sub_w: usize,
    sub_h: usize,
    keys: &mut [u32],
    vals: &mut [u16],
    out: &mut Vec<u8>,
) {
    // 8192-slot open-addressing table: key = (prefix << 8) | suffix, stored as u32 (0 = empty).
    const HASH_MASK: usize = LZW_HASH_SIZE - 1;
    keys.fill(0);

    let mut bit_buf: u32 = 0;
    let mut bit_count: u8 = 0;
    let mut sub_block = [0u8; 255];
    let mut sub_len: usize = 0;

    let flush_sub = |sub_block: &[u8; 255], sub_len: &mut usize, out: &mut Vec<u8>| {
        if *sub_len > 0 {
            out.push(*sub_len as u8);
            out.extend_from_slice(&sub_block[..*sub_len]);
            *sub_len = 0;
        }
    };

    let emit_code = |code: u16,
                     code_size: u8,
                     bit_buf: &mut u32,
                     bit_count: &mut u8,
                     sub_block: &mut [u8; 255],
                     sub_len: &mut usize,
                     out: &mut Vec<u8>| {
        *bit_buf |= (code as u32) << *bit_count;
        *bit_count += code_size;
        while *bit_count >= 8 {
            sub_block[*sub_len] = (*bit_buf & 0xFF) as u8;
            *sub_len += 1;
            if *sub_len == 255 {
                flush_sub(sub_block, sub_len, out);
            }
            *bit_buf >>= 8;
            *bit_count -= 8;
        }
    };

    let mut code_size: u8 = LZW_MIN_CODE_SIZE + 1; // 9 bits
    let mut next_code: u16 = FIRST_FREE_CODE;
    emit_code(
        CLEAR_CODE,
        code_size,
        &mut bit_buf,
        &mut bit_count,
        &mut sub_block,
        &mut sub_len,
        out,
    );

    let mut prefix: Option<u16> = None;

    for row in 0..sub_h {
        let row_off = (y0 + row) * stride + x0;
        for col in 0..sub_w {
            let sym = indices[row_off + col];
            let Some(p) = prefix else {
                prefix = Some(sym as u16);
                continue;
            };
            // Encode key as non-zero u32: ((p + 1) << 8) | sym
            let key = (((p as u32) + 1) << 8) | (sym as u32);
            let mut slot = ((key.wrapping_mul(2654435761)) >> 19) as usize & HASH_MASK;
            let mut found: Option<u16> = None;
            loop {
                let k = keys[slot];
                if k == 0 {
                    break;
                }
                if k == key {
                    found = Some(vals[slot]);
                    break;
                }
                slot = (slot + 1) & HASH_MASK;
            }

            if let Some(code) = found {
                prefix = Some(code);
            } else {
                emit_code(
                    p,
                    code_size,
                    &mut bit_buf,
                    &mut bit_count,
                    &mut sub_block,
                    &mut sub_len,
                    out,
                );
                if (next_code as usize) < MAX_TABLE_SIZE {
                    keys[slot] = key;
                    vals[slot] = next_code;
                    next_code += 1;
                    if next_code > (1u16 << code_size) && code_size < 12 {
                        code_size += 1;
                    }
                } else {
                    emit_code(
                        CLEAR_CODE,
                        code_size,
                        &mut bit_buf,
                        &mut bit_count,
                        &mut sub_block,
                        &mut sub_len,
                        out,
                    );
                    keys.fill(0);
                    next_code = FIRST_FREE_CODE;
                    code_size = LZW_MIN_CODE_SIZE + 1;
                }
                prefix = Some(sym as u16);
            }
        }
    }

    if let Some(p) = prefix {
        emit_code(
            p,
            code_size,
            &mut bit_buf,
            &mut bit_count,
            &mut sub_block,
            &mut sub_len,
            out,
        );
    }

    emit_code(
        EOI_CODE,
        code_size,
        &mut bit_buf,
        &mut bit_count,
        &mut sub_block,
        &mut sub_len,
        out,
    );

    if bit_count > 0 {
        sub_block[sub_len] = (bit_buf & 0xFF) as u8;
        sub_len += 1;
    }
    flush_sub(&sub_block, &mut sub_len, out);
    // Block terminator
    out.push(0x00);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal LZW decoder used strictly in tests to prove encoded sub-blocks roundtrip 100%.
    fn decode_lzw_blocks(data: &[u8]) -> Vec<u8> {
        let mut packed = Vec::new();
        let mut pos = 0usize;
        while pos < data.len() {
            let len = data[pos] as usize;
            pos += 1;
            if len == 0 {
                break;
            }
            packed.extend_from_slice(&data[pos..pos + len]);
            pos += len;
        }

        let mut bit_pos = 0usize;
        let read_code = |bit_pos: &mut usize, width: usize| -> u16 {
            let mut val = 0u32;
            for i in 0..width {
                let b = (*bit_pos) / 8;
                let bit = (*bit_pos) % 8;
                if b < packed.len() && ((packed[b] >> bit) & 1) != 0 {
                    val |= 1u32 << i;
                }
                *bit_pos += 1;
            }
            val as u16
        };

        let mut dict: Vec<Vec<u8>> = (0..=255u8).map(|b| vec![b]).collect();
        dict.push(Vec::new()); // 256 Clear
        dict.push(Vec::new()); // 257 EOI
        let mut code_size = 9usize;
        let mut out = Vec::new();
        let mut prev: Option<Vec<u8>> = None;

        while bit_pos + code_size <= packed.len() * 8 {
            let code = read_code(&mut bit_pos, code_size);
            if code == CLEAR_CODE {
                dict.truncate(258);
                code_size = 9;
                prev = None;
                continue;
            }
            if code == EOI_CODE {
                break;
            }
            let entry = if (code as usize) < dict.len() {
                dict[code as usize].clone()
            } else if let Some(ref p) = prev {
                let mut e = p.clone();
                e.push(p[0]);
                e
            } else {
                break;
            };
            out.extend_from_slice(&entry);
            if let Some(ref p) = prev {
                if dict.len() < MAX_TABLE_SIZE {
                    let mut combined = p.clone();
                    combined.push(entry[0]);
                    dict.push(combined);
                    if dict.len() == (1 << code_size) && code_size < 12 {
                        code_size += 1;
                    }
                }
            }
            prev = Some(entry);
        }
        out
    }

    #[test]
    fn gif_header_palette_loop_and_lzw_roundtrip() {
        let mut enc = GifEncoder::new(8, 6);
        let mut frame1 = vec![0xFFEA_580Cu32; 8 * 6];
        frame1[0] = 0xFF00_0000;
        frame1[47] = 0xFFFF_FFFF;
        enc.push_frame_bgra(&frame1, 7);

        // Second frame changes only a 2×2 patch at (3, 2) -> delta compression kicks in!
        let mut frame2 = frame1.clone();
        frame2[2 * 8 + 3] = 0xFF00_FF00;
        frame2[3 * 8 + 4] = 0xFF00_FF00;
        enc.push_frame_bgra(&frame2, 7);
        assert_eq!(enc.frame_count(), 2);

        let bytes = enc.finish();
        // Verify GIF89a signature, dimensions, GCT flag, NETSCAPE2.0 loop, and trailer 0x3B.
        assert_eq!(&bytes[0..6], b"GIF89a");
        assert_eq!(u16::from_le_bytes([bytes[6], bytes[7]]), 8);
        assert_eq!(u16::from_le_bytes([bytes[8], bytes[9]]), 6);
        assert_eq!(bytes[10], 0xF7);
        assert_eq!(&bytes[13 + 768 + 3..13 + 768 + 14], b"NETSCAPE2.0");
        assert_eq!(*bytes.last().unwrap(), 0x3B);

        // Verify frame 1 LZW decodes back to exact quantized indices.
        let frame1_gce = 13 + 768 + 19;
        assert_eq!(&bytes[frame1_gce..frame1_gce + 3], &[0x21, 0xF9, 0x04]);
        let img_desc = frame1_gce + 8;
        assert_eq!(bytes[img_desc], 0x2C);
        assert_eq!(bytes[img_desc + 10], LZW_MIN_CODE_SIZE);
        let decoded = decode_lzw_blocks(&bytes[img_desc + 11..]);
        let expected: Vec<u8> = frame1.iter().map(|&p| quantize_bgra(p)).collect();
        assert_eq!(decoded, expected);
    }
}

