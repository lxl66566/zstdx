//! Runtime SIMD-tier selection for the decode hot loops.
//!
//! The decode paths dispatch on BMI2 (variable shifts compile to single-uop
//! shlx/shrx) and AVX2 (the uniform literal lane's `pshufb` code-to-symbol
//! lookup). Haswell (2013) and Zen (2017) introduced AVX2 and BMI2 in the
//! same generation and no later silicon drops either, so both ride the top
//! tier real silicon reaches (see `Tier::Bmi2`). `ZSTDX_DEC_SIMD_TIER`
//! forces a tier so the path a lower-tier CPU would take can be measured and
//! roundtrip-gated on any machine: `scalar` or `bmi2`, unset means detect. An
//! invalid value warns and falls back to detection: a stray variable must
//! not abort a library host, and the warning keeps a typo from silently
//! benching the wrong tier.

use std::sync::OnceLock;

/// Decode dispatch tier, ordered by capability.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tier {
    /// Baseline x86-64: destructive `cl` shifts and the scalar literal pair
    /// loop.
    Scalar,
    /// BMI2 three-operand variable shifts and AVX2 vector kernels. Haswell
    /// (2013) and Zen (2017) introduced AVX2 and BMI2 in the same generation,
    /// and no later silicon drops either — there is no real CPU between this
    /// tier and `Scalar`, so no intermediate (e.g. AVX2-only) decode tier is
    /// constructible. Each site feature-checks its own instruction set, so
    /// detection falls back to the scalar body where a feature is missing.
    Bmi2,
}

impl Tier {
    fn parse(value: &str) -> Option<Tier> {
        match value.trim() {
            "scalar" => Some(Tier::Scalar),
            "bmi2" => Some(Tier::Bmi2),
            _ => None,
        }
    }
}

/// Whether the AVX2 uniform-literal lane kernel may run. Shares the BMI2
/// tier clamp: the `scalar` override keeps the scalar lane, and a CPU that
/// reaches the tier without AVX2 falls back to it as well.
#[inline]
pub(super) fn avx2() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| bmi2() && std::is_x86_feature_detected!("avx2"))
}

/// Whether the BMI2 decode instantiations may run. The decision is cached:
/// the env var is read and the feature detected once per process.
#[inline]
pub(super) fn bmi2() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        let Ok(value) = std::env::var("ZSTDX_DEC_SIMD_TIER") else {
            return std::is_x86_feature_detected!("bmi2");
        };
        match Tier::parse(&value) {
            Some(Tier::Scalar) => false,
            Some(Tier::Bmi2) => {
                // Forcing is a bench affordance; keep it a panic, not SIGILL,
                // on machines that cannot execute the tier.
                assert!(
                    std::is_x86_feature_detected!("bmi2"),
                    "ZSTDX_DEC_SIMD_TIER=bmi2 on a CPU without BMI2"
                );
                true
            },
            None => {
                // Warn, then fall back to detection. The tier is resolved
                // once per process, so the message also fires exactly once.
                #[cfg(feature = "std")]
                std::eprintln!(
                    "warning: ZSTDX_DEC_SIMD_TIER={value:?} is invalid (scalar|bmi2 or unset); \
                     using the detected tier"
                );
                std::is_x86_feature_detected!("bmi2")
            },
        }
    })
}

#[cfg(test)]
mod tests {
    use super::Tier;

    #[test]
    fn parses_exact_names() {
        assert_eq!(Tier::parse("scalar"), Some(Tier::Scalar));
        assert_eq!(Tier::parse("bmi2"), Some(Tier::Bmi2));
        assert_eq!(Tier::parse("  bmi2  "), Some(Tier::Bmi2));
        for invalid in ["avx2", "sse2", "", "auto "] {
            assert_eq!(Tier::parse(invalid), None, "{invalid:?}");
        }
    }
}
