//! Embedding models behind one interface. The built-in model is a lexical hashing model:
//! folded words and character trigrams hashed into a fixed number of dimensions with
//! sublinear term frequencies and L2 normalization. It needs no model files and no network,
//! captures spelling variants and shared roots, and is not a neural network: it does not know
//! synonyms. Other models can be added behind [`Embedder`] with their own identifiers.

use four_eve_catalog::normalize::{NORMALIZER_VERSION, fold};
use std::collections::HashMap;

pub trait Embedder {
    /// Stable model identifier recorded in every index built with it.
    fn model(&self) -> &str;
    fn dimensions(&self) -> usize;
    /// Description of the preprocessing, recorded with the index.
    fn preprocessing(&self) -> String;
    /// A unit-length vector (or all zeros for text without words).
    fn embed(&self, text: &str) -> Vec<f32>;
}

pub struct HashingEmbedder {
    dims: usize,
}

pub const HASHING_MODEL: &str = "4eve-hashing-ngram-v1";

impl Default for HashingEmbedder {
    fn default() -> Self {
        Self { dims: 384 }
    }
}

/// FNV-1a 64-bit: stable across platforms and releases, which the index format relies on.
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

impl Embedder for HashingEmbedder {
    fn model(&self) -> &str {
        HASHING_MODEL
    }

    fn dimensions(&self) -> usize {
        self.dims
    }

    fn preprocessing(&self) -> String {
        format!("{NORMALIZER_VERSION} folding; words and character trigrams of words (with boundary marks); FNV-1a hashing with sign; 1+ln(tf); L2")
    }

    fn embed(&self, text: &str) -> Vec<f32> {
        let mut counts: HashMap<String, f32> = HashMap::new();
        for word in fold(text).split(' ').filter(|w| !w.is_empty()) {
            *counts.entry(format!("w:{word}")).or_default() += 1.0;
            let marked: Vec<char> = format!("<{word}>").chars().collect();
            for gram in marked.windows(3) {
                *counts.entry(format!("g:{}", gram.iter().collect::<String>())).or_default() += 0.5;
            }
        }
        let mut v = vec![0f32; self.dims];
        for (feature, tf) in counts {
            let h = fnv1a(feature.as_bytes());
            let slot = (h % self.dims as u64) as usize;
            let sign = if (h >> 63) == 0 { 1.0 } else { -1.0 };
            v[slot] += sign * (1.0 + tf.ln());
        }
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > 0.0 {
            for x in &mut v {
                *x /= norm;
            }
        }
        v
    }
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spelling_variants_are_close_and_unrelated_texts_are_not() {
        let e = HashingEmbedder::default();
        let a = e.embed("Târgu Jiu bridge");
        let b = e.embed("Targu Jiu bridges");
        let c = e.embed("kettle saddle ledger");
        assert!((a.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 1e-4, "unit length");
        assert!(cosine(&a, &b) > 0.7, "diacritics and plurals stay close: {}", cosine(&a, &b));
        assert!(cosine(&a, &c) < 0.2, "unrelated words stay apart: {}", cosine(&a, &c));
        assert_eq!(e.embed("Târgu Jiu bridge"), a, "deterministic");
    }
}
