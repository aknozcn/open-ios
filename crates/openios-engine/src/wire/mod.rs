//! The scene wire format: how a front-end sends a [`Transaction`] as bytes.
//!
//! Header `OISC`, u32 version, u32 op count, then the ops, all little endian.
//! The byte layout of every type is declared in `schema/scene.schema`; the
//! encoder and decoder in `generated.rs` and the Swift encoder are generated
//! from it (see the schema for how to add a kind or a property).
//!
//! Decoding is bounds-checked: truncated input, unknown tags, bad UTF-8, NaN,
//! oversized counts and trailing bytes are errors, never panics, and no
//! length is trusted before it is checked against the bytes that remain.

#[rustfmt::skip]
mod generated;
#[cfg(test)]
mod schema_gen;
#[cfg(test)]
mod tests;

use crate::scene::{Op, Transaction};

const MAGIC: &[u8; 4] = b"OISC";
/// Most ops, list items or bytes of one string accepted in one place.
pub const MAX_COUNT: usize = 1 << 20;

/// Why bytes are not a transaction (or a transaction cannot be encoded).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WireError {
    #[error("scene data is truncated")]
    Truncated,
    #[error("bad scene header")]
    BadHeader,
    #[error("unsupported scene version {0}")]
    BadVersion(u32),
    #[error("unknown tag {tag} for {ty}")]
    UnknownTag { ty: &'static str, tag: u8 },
    #[error("a string is not valid UTF-8")]
    BadUtf8,
    #[error("a number is NaN")]
    Nan,
    #[error("a boolean is neither 0 nor 1")]
    BadBool,
    #[error("a count or length is too large")]
    TooLarge,
    #[error("{0} bytes follow the last op")]
    TrailingBytes(usize),
}

/// Reads wire values from a byte slice.
pub struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], WireError> {
        if self.0.len() < n {
            return Err(WireError::Truncated);
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], WireError> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    pub fn u8(&mut self) -> Result<u8, WireError> {
        Ok(self.array::<1>()?[0])
    }

    pub fn u16(&mut self) -> Result<u16, WireError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    pub fn u32(&mut self) -> Result<u32, WireError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub fn u64(&mut self) -> Result<u64, WireError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    /// NaN is never valid.
    pub fn f32(&mut self) -> Result<f32, WireError> {
        let value = f32::from_bits(self.u32()?);
        if value.is_nan() {
            return Err(WireError::Nan);
        }
        Ok(value)
    }

    pub fn bool(&mut self) -> Result<bool, WireError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(WireError::BadBool),
        }
    }

    /// A `usize` sent as a u32.
    pub fn usize(&mut self) -> Result<usize, WireError> {
        usize::try_from(self.u32()?).map_err(|_| WireError::TooLarge)
    }

    pub fn string(&mut self) -> Result<String, WireError> {
        let len = self.usize()?;
        if len > MAX_COUNT {
            return Err(WireError::TooLarge);
        }
        let bytes = self.take(len)?;
        std::str::from_utf8(bytes)
            .map(str::to_string)
            .map_err(|_| WireError::BadUtf8)
    }

    /// A list length. `min_item` is the fewest bytes one item takes, so a
    /// huge count cannot be larger than the data that is left.
    pub fn count(&mut self, min_item: usize) -> Result<usize, WireError> {
        let count = self.usize()?;
        let needed = count.checked_mul(min_item.max(1));
        if count > MAX_COUNT || needed.is_none_or(|n| n > self.0.len()) {
            return Err(WireError::TooLarge);
        }
        Ok(count)
    }
}

/// Appends wire values to a buffer.
pub struct Writer(Vec<u8>);

impl Writer {
    pub fn u8(&mut self, v: u8) {
        self.0.push(v);
    }

    pub fn u16(&mut self, v: u16) {
        self.0.extend(v.to_le_bytes());
    }

    pub fn u32(&mut self, v: u32) {
        self.0.extend(v.to_le_bytes());
    }

    pub fn u64(&mut self, v: u64) {
        self.0.extend(v.to_le_bytes());
    }

    pub fn f32(&mut self, v: f32) {
        self.0.extend(v.to_le_bytes());
    }

    pub fn bool(&mut self, v: bool) {
        self.0.push(u8::from(v));
    }

    pub fn usize(&mut self, v: usize) -> Result<(), WireError> {
        self.u32(u32::try_from(v).map_err(|_| WireError::TooLarge)?);
        Ok(())
    }

    pub fn count(&mut self, n: usize) -> Result<(), WireError> {
        if n > MAX_COUNT {
            return Err(WireError::TooLarge);
        }
        self.usize(n)
    }

    pub fn string(&mut self, v: &str) -> Result<(), WireError> {
        self.count(v.len())?;
        self.0.extend(v.as_bytes());
        Ok(())
    }
}

/// The wire bytes of `tx`.
pub fn encode(tx: &Transaction) -> Result<Vec<u8>, WireError> {
    let mut w = Writer(MAGIC.to_vec());
    w.u32(generated::VERSION);
    w.count(tx.ops.len())?;
    for op in &tx.ops {
        generated::encode_op(&mut w, op)?;
    }
    Ok(w.0)
}

/// Parses wire bytes into a transaction. The transaction is not validated
/// against a scene; [`Scene::commit`](crate::scene::Scene::commit) does that.
pub fn decode(bytes: &[u8]) -> Result<Transaction, WireError> {
    let mut r = Reader(bytes);
    if r.take(4)? != MAGIC {
        return Err(WireError::BadHeader);
    }
    let version = r.u32()?;
    if version != generated::VERSION {
        return Err(WireError::BadVersion(version));
    }
    let count = r.count(1)?;
    let mut ops: Vec<Op> = Vec::with_capacity(count);
    for _ in 0..count {
        ops.push(generated::decode_op(&mut r)?);
    }
    if !r.0.is_empty() {
        return Err(WireError::TrailingBytes(r.0.len()));
    }
    Ok(Transaction { ops })
}

/// The text of the generated Rust codec, as the checked-in schema produces it.
#[cfg(test)]
pub(crate) fn generate() -> Result<(String, String), String> {
    let schema = schema_gen::parse(include_str!("../../schema/scene.schema"))?;
    Ok((schema_gen::rust(&schema), schema_gen::swift(&schema)))
}
