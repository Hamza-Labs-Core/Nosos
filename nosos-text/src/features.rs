// SPDX-License-Identifier: MPL-2.0
use crate::{ttf_parser::Tag, Feature};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn optional_features_leave_required_ligatures_alone() {
        for (mode, bits) in [
            ("none", 0),
            ("standard", 1),
            ("contextual", 2),
            ("historical", 4),
            ("discretionary", 8),
            ("all", 15),
        ] {
            let choices = Features {
                ligatures: Some(bits),
                old_style: Some(true),
                tabular: Some(false),
                sets: 1 << 19,
            };
            assert_eq!(choices.ligature_name(), Some(mode));
            let mut features = Vec::new();
            choices.append(&mut features);
            let value = |tag: &[u8; 4]| {
                features
                    .iter()
                    .find(|f| f.tag == Tag::from_bytes(tag))
                    .map(|f| f.value)
            };
            assert_eq!(value(b"rlig"), None);
            assert_eq!(value(b"liga"), Some(u32::from(bits & 1 != 0)));
            for tag in [b"onum", b"pnum", b"ss20"] {
                assert_eq!(value(tag), Some(1));
            }
        }
    }
}

/// Optional OpenType switches. Required shaping features (rlig, init, medi,
/// fina, etc.) always remain under the script shaper's control.
#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
pub struct Features {
    pub ligatures: Option<u8>,
    pub old_style: Option<bool>,
    pub tabular: Option<bool>,
    pub sets: u32,
}
impl Features {
    pub fn ligature_name(self) -> Option<&'static str> {
        const NAMES: [&str; 16] = [
            "none",
            "standard",
            "contextual",
            "standardContextual",
            "historical",
            "standardHistorical",
            "contextualHistorical",
            "standardContextualHistorical",
            "discretionary",
            "standardDiscretionary",
            "contextualDiscretionary",
            "standardContextualDiscretionary",
            "historicalDiscretionary",
            "standardHistoricalDiscretionary",
            "contextualHistoricalDiscretionary",
            "all",
        ];
        Some(NAMES[(self.ligatures? & 15) as usize])
    }
    pub fn ligature_bits(name: &str) -> Option<u8> {
        (0..=15).find(|&bits| {
            Self {
                ligatures: Some(bits),
                ..Default::default()
            }
            .ligature_name()
                == Some(name)
        })
    }
    pub(crate) fn append(self, features: &mut Vec<Feature>) {
        let mut set = |tag: &[u8; 4], on: bool| {
            features.push(Feature::new(Tag::from_bytes(tag), u32::from(on), ..))
        };
        if let Some(bits) = self.ligatures {
            for (i, tag) in [b"liga", b"clig", b"hlig", b"dlig"].iter().enumerate() {
                set(tag, bits & (1 << i) != 0);
            }
        }
        if let Some(old) = self.old_style {
            set(b"onum", old);
            set(b"lnum", !old);
        }
        if let Some(tab) = self.tabular {
            set(b"tnum", tab);
            set(b"pnum", !tab);
        }
        for id in 1..=20u8 {
            if self.sets & (1 << (id - 1)) != 0 {
                set(&[b's', b's', b'0' + id / 10, b'0' + id % 10], true);
            }
        }
    }
}
