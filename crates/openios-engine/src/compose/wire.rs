//! The `SCRL` section of a pipe frame: the scroll regions of a display list,
//! as `u32` count and then 57 bytes per region (little endian):
//!
//! `u64 id, u64 key_hash, u64 parent (0 = none), 4 x f32 viewport (x y w h),
//! 2 x f32 content (w h), 2 x f32 max offset (x y), u8 flags`
//!
//! flags: bit 0 horizontal, bit 1 vertical, bit 2 indicators, bit 3 disabled;
//! the other bits must be 0. Decoding checks every length and value and never
//! panics: bad bytes are a [`RegionsError`].

use super::ScrollRegion;
use crate::layout::Rect;

/// Most regions one frame may carry.
pub const MAX_REGIONS: usize = 4096;
const RECORD: usize = 8 * 3 + 4 * 8 + 1;

const HORIZONTAL: u8 = 1;
const VERTICAL: u8 = 2;
const INDICATORS: u8 = 4;
const DISABLED: u8 = 8;

/// Why the bytes of a `SCRL` section were not accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RegionsError {
    #[error("the scroll regions end too early")]
    Truncated,
    #[error("bytes are left after the scroll regions")]
    Trailing,
    #[error("{0} scroll regions are over the limit")]
    TooMany(usize),
    #[error("bad scroll region: {0}")]
    Bad(&'static str),
}

/// The bytes of `regions` (in the order given: outermost first).
pub fn encode_regions(regions: &[ScrollRegion]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + regions.len() * RECORD);
    out.extend_from_slice(&(regions.len() as u32).to_le_bytes());
    for r in regions {
        out.extend_from_slice(&r.id.to_le_bytes());
        out.extend_from_slice(&r.key_hash.to_le_bytes());
        out.extend_from_slice(&r.parent.unwrap_or(0).to_le_bytes());
        for v in [
            r.viewport.x,
            r.viewport.y,
            r.viewport.w,
            r.viewport.h,
            r.content.0,
            r.content.1,
            r.max_offset.0,
            r.max_offset.1,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        let mut flags = 0;
        if r.horizontal {
            flags |= HORIZONTAL;
        }
        if r.vertical {
            flags |= VERTICAL;
        }
        if r.indicators {
            flags |= INDICATORS;
        }
        if r.disabled {
            flags |= DISABLED;
        }
        out.push(flags);
    }
    out
}

fn u64_at(data: &[u8], at: usize) -> u64 {
    let mut raw = [0u8; 8];
    raw.copy_from_slice(&data[at..at + 8]);
    u64::from_le_bytes(raw)
}

fn f32_at(data: &[u8], at: usize) -> f32 {
    let mut raw = [0u8; 4];
    raw.copy_from_slice(&data[at..at + 4]);
    f32::from_le_bytes(raw)
}

/// The regions in `data`. A region's parent must be one that comes before it
/// (the order is pre-order), ids are unique and not 0, and every length is
/// finite and not negative.
pub fn decode_regions(data: &[u8]) -> Result<Vec<ScrollRegion>, RegionsError> {
    let count = data.get(..4).ok_or(RegionsError::Truncated)?;
    let count = u32::from_le_bytes([count[0], count[1], count[2], count[3]]) as usize;
    if count > MAX_REGIONS {
        return Err(RegionsError::TooMany(count));
    }
    let body = &data[4..];
    let want = count * RECORD;
    if body.len() < want {
        return Err(RegionsError::Truncated);
    }
    if body.len() > want {
        return Err(RegionsError::Trailing);
    }
    let mut out: Vec<ScrollRegion> = Vec::with_capacity(count);
    for i in 0..count {
        let r = &body[i * RECORD..(i + 1) * RECORD];
        let id = u64_at(r, 0);
        if id == 0 || out.iter().any(|o| o.id == id) {
            return Err(RegionsError::Bad("id"));
        }
        let parent = match u64_at(r, 16) {
            0 => None,
            p if out.iter().any(|o| o.id == p) => Some(p),
            _ => return Err(RegionsError::Bad("parent")),
        };
        let n: Vec<f32> = (0..8).map(|k| f32_at(r, 24 + k * 4)).collect();
        // A viewport may sit at a negative position (inside scrolled content),
        // but sizes and offsets never are negative.
        if !n[0].is_finite()
            || !n[1].is_finite()
            || n[2..].iter().any(|v| !v.is_finite() || *v < 0.0)
        {
            return Err(RegionsError::Bad("length"));
        }
        let flags = r[RECORD - 1];
        if flags & !(HORIZONTAL | VERTICAL | INDICATORS | DISABLED) != 0 {
            return Err(RegionsError::Bad("flags"));
        }
        out.push(ScrollRegion {
            id,
            key_hash: u64_at(r, 8),
            parent,
            viewport: Rect {
                x: n[0],
                y: n[1],
                w: n[2],
                h: n[3],
            },
            content: (n[4], n[5]),
            max_offset: (n[6], n[7]),
            horizontal: flags & HORIZONTAL != 0,
            vertical: flags & VERTICAL != 0,
            indicators: flags & INDICATORS != 0,
            disabled: flags & DISABLED != 0,
        });
    }
    Ok(out)
}
