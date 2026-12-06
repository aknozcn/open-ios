//! Fonts embedded in the library (Inter, see `assets/fonts/OFL.txt`).

/// A font file embedded in the binary.
#[derive(Debug, Clone, Copy)]
pub struct BundledFont {
    /// File name without the extension, e.g. `Inter-Regular`.
    pub name: &'static str,
    /// Raw TrueType file contents.
    pub data: &'static [u8],
}

impl BundledFont {
    /// Size of the embedded file in bytes.
    pub fn byte_size(&self) -> usize {
        self.data.len()
    }

    /// Whether the data starts with the TrueType version tag `0x00010000`.
    pub fn has_valid_ttf_header(&self) -> bool {
        self.data.starts_with(&[0x00, 0x01, 0x00, 0x00])
    }
}

macro_rules! bundled {
    ($name:literal) => {
        BundledFont {
            name: $name,
            data: include_bytes!(concat!("../assets/fonts/", $name, ".ttf")),
        }
    };
}

const FONTS: &[BundledFont] = &[
    bundled!("Inter-Regular"),
    bundled!("Inter-Medium"),
    bundled!("Inter-SemiBold"),
    bundled!("Inter-Bold"),
];

/// All fonts embedded in the library.
pub fn bundled_fonts() -> &'static [BundledFont] {
    FONTS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_all_inter_weights_with_valid_headers() {
        let names: Vec<_> = bundled_fonts().iter().map(|f| f.name).collect();
        assert_eq!(
            names,
            [
                "Inter-Regular",
                "Inter-Medium",
                "Inter-SemiBold",
                "Inter-Bold"
            ]
        );
        for font in bundled_fonts() {
            assert!(font.byte_size() > 100_000, "{} too small", font.name);
            assert!(font.has_valid_ttf_header(), "{} bad header", font.name);
        }
    }

    #[test]
    fn rejects_non_ttf_data() {
        let font = BundledFont {
            name: "bogus",
            data: b"OTTO",
        };
        assert!(!font.has_valid_ttf_header());
    }
}
