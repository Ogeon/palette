//! Algorithms for calculating the difference between colors.
//!
//! ## Selecting an algorithm
//!
//! Different distance/difference algorithms and formulas are good for different
//! situations. Some are faster but less accurate and some may only be suitable
//! for certain color spaces. This table may help navigating the options a bit
//! by summarizing the difference between the traits in this module.
//!
//! **Disclaimer:** _This is not an actual benchmark! It's always best to test
//! and evaluate the differences in an actual application, when possible._
//!
//! Property explanations:
//! - **Complexity:** Low complexity options are generally faster than high
//!   complexity options.
//! - **Accuracy:** How the numerical difference compares to the perceived
//!   difference. May differ with the color space.
//!
//! | Trait | Complexity | Accuracy | Notes |
//! |-------|------------|----------|-------|
//! | [`Ciede2000`] | High | High for small differences, lower for large differences | The de-facto standard, but requires complex calculations to compensate for increased errors in certain areas of the CIE L\*a\*b\* (CIELAB) space.
//! | [`ImprovedCiede2000`] | High | High for small differences, lower for large differences | A general improvement of [`Ciede2000`], using a formula by Huang et al.
//! | [`DeltaE`] | Usually low | Medium to high | The formula differs between color spaces and may not always be the best. Other formulas, such as [`Ciede2000`], may be preferred for some spaces.
//! | [`ImprovedDeltaE`] | Usually low to medium | Medium to high | A general improvement of [`DeltaE`], using a formula by Huang et al.
//! | [`EuclideanDistance`] | Low | Medium to high for perceptually uniform spaces, otherwise low | Can be good enough for perceptually uniform spaces or as a "quick and dirty" check.
//! | [`HyAb`] | Low | High accuracy for medium to large differences. Less accurate than CIEDE2000 for small differences, but still performs well and is much less computationally expensive. | Similar to Euclidean distance, but separates lightness and chroma more. Limited to Cartesian spaces with a lightness axis and a chroma plane.
//! | [`Wcag21RelativeContrast`] | Low | Low and only compares lightness | Meant for checking contrasts in computer graphics (such as between text and background colors), assuming sRGB. Mostly useful as a hint or for checking WCAG 2.1 compliance, considering the criticism it has received.

use core::ops::{Add, BitAnd, BitOr, Div, Mul};

use crate::{
    angle::RealAngle,
    bool_mask::{BoolMask, HasBoolMask, LazySelect, Select},
    convert::IntoColorUnclamped,
    num::{Abs, Arithmetics, Exp, MinMax, One, PartialCmp, Powf, Real, Sqrt, Trigonometry, Zero},
    white_point::D65,
    Lab, Lch, LinLuma,
};

/// A trait for calculating the color difference between two colors.
#[deprecated(
    since = "0.7.2",
    note = "replaced by `palette::color_difference::Ciede2000`"
)]
pub trait ColorDifference {
    /// The type of the calculated color difference.
    type Scalar;

    /// Return the difference or distance between two colors.
    #[must_use]
    fn get_color_difference(self, other: Self) -> Self::Scalar;
}

/// Calculate the CIEDE2000 Δ*E\** (Delta E) color difference between two
/// colors.
///
/// CIEDE2000 is a formula by the CIE that calculates a distance metric, Δ*E\**
/// (also known as Delta E), as an estimate of perceived color distance or
/// difference. CIEDE2000 is an improvement over Δ*E* (see [`DeltaE`]) for CIE
/// L\*a\*b\* and CIE L\*C\*h° (see [`Lab`] and [`Lch`]).
///
/// There is a "just noticeable difference" between two colors when the Δ*E\**
/// is roughly greater than 1. Thus, the color difference is more suited for
/// calculating small distances between colors as opposed to large differences.
#[doc(alias = "ColorDifference")]
pub trait Ciede2000 {
    /// The type for the Δ*E\** (Delta E).
    type Scalar;

    /// Calculate the CIEDE2000 Δ*E\** (Delta E) color difference between `self` and `other`.
    #[must_use]
    fn difference(self, other: Self) -> Self::Scalar;
}

/// Calculate the CIEDE2000 Δ*E'* (improved IEDE2000 Δ*E\**) color difference.
///
/// The "improved CIEDE2000" uses the output of [`Ciede2000`] and enhances it
/// according to *Power functions improving the performance of color-difference
/// formulas* by Huang et al.
pub trait ImprovedCiede2000: Ciede2000 {
    /// Calculate the CIEDE2000 Δ*E'* (improved IEDE2000 Δ*E\**) color
    /// difference between `self` and `other`.
    #[must_use]
    fn improved_difference(self, other: Self) -> Self::Scalar;
}

impl<C> ImprovedCiede2000 for C
where
    C: Ciede2000,
    C::Scalar: Real + Mul<C::Scalar, Output = C::Scalar> + Powf,
{
    #[inline]
    fn improved_difference(self, other: Self) -> Self::Scalar {
        // Coefficients from "Power functions improving the performance of
        // color-difference formulas" by Huang et al.
        // https://opg.optica.org/oe/fulltext.cfm?uri=oe-23-1-597&id=307643
        C::Scalar::from_f64(1.43) * self.difference(other).powf(C::Scalar::from_f64(0.7))
    }
}

/// Container of components necessary to calculate CIEDE color difference
pub(crate) struct LabColorDiff<T> {
    /// Lab color lightness
    pub l: T,
    /// Lab color a* value
    pub a: T,
    /// Lab color b* value
    pub b: T,
    /// Lab color chroma value
    pub chroma: T,
}

/// Overflow- and underflow-safe scaled hypotenuse fallback `mx * sqrt(1 + (mn / mx)^2)`.
#[cold]
#[inline(never)]
fn fast_hypot_scaled<T>(x: T, y: T) -> T
where
    T: Real + One + Zero + Abs + Sqrt + Arithmetics + PartialCmp + Clone,
    T::Mask: LazySelect<T> + BitAnd<Output = T::Mask> + BitOr<Output = T::Mask>,
{
    let ax = x.abs();
    let ay = y.abs();
    let mx = lazy_select! {
        if ax.lt(&ay) => ay.clone(),
        else => ax.clone(),
    };
    let mn = lazy_select! {
        if ax.lt(&ay) => ax,
        else => ay,
    };
    let inf = T::from_f64(f64::INFINITY);

    lazy_select! {
        if mx.eq(&inf) | mn.eq(&inf) => inf.clone(),
        if mx.eq(&T::zero()) & mn.eq(&T::zero()) => T::zero(),
        else => {
            let r = mn / &mx;
            mx.clone() * (T::one() + r.clone() * &r).sqrt()
        },
    }
}

/// Fast overflow- and underflow-safe hypotenuse `sqrt(x^2 + y^2)`.
///
/// Computes `s = x^2 + y^2` directly; when `s` lies in `[1e-30, 1e30]`
/// (well inside `f32` and `f64` normal ranges with zero overflow or underflow),
/// returns `s.sqrt()` directly without division or `libm::hypot`. Outside that
/// range (zero, subnormal-risk, huge, or infinite inputs), calls the cold
/// scaled fallback `mx * sqrt(1 + (mn / mx)^2)`.
#[inline]
fn fast_hypot<T>(x: T, y: T) -> T
where
    T: Real + One + Zero + Abs + Sqrt + Arithmetics + PartialCmp + Clone,
    T::Mask: LazySelect<T> + BitAnd<Output = T::Mask> + BitOr<Output = T::Mask>,
{
    let s = x.clone() * &x + y.clone() * &y;
    if s.gt_eq(&T::from_f64(1e-30)).is_true() && s.lt_eq(&T::from_f64(1e30)).is_true() {
        return s.sqrt();
    }
    fast_hypot_scaled(x, y)
}

/// Compute `x^7` using 4 multiplications, avoiding runtime `powi` calls.
#[inline]
fn pow7<T>(x: T) -> T
where
    T: Arithmetics + Clone,
{
    let x2 = x.clone() * &x;
    let x4 = x2.clone() * &x2;
    x4 * x2 * x
}

/// Evaluate `sin(x)` on `[-pi/2, pi/2]` via a degree-21 Estrin-grouped
/// Maclaurin polynomial, achieving <= 1 ULP in `f64` and 0 ULP in `f32`
/// without calling `libm::sin`/`sinf`.
#[inline]
fn sin_half_pi<T>(x: T) -> T
where
    T: Real + Arithmetics + Clone,
{
    let x2 = x.clone() * &x;
    let x4 = x2.clone() * &x2;
    let x8 = x4.clone() * &x4;

    let q0 = T::from_f64(-1.0 / 6.0) + x2.clone() * T::from_f64(1.0 / 120.0);
    let q1 = T::from_f64(-1.0 / 5_040.0) + x2.clone() * T::from_f64(1.0 / 362_880.0);
    let q2 = T::from_f64(-1.0 / 39_916_800.0) + x2.clone() * T::from_f64(1.0 / 6_227_020_800.0);
    let q3 = T::from_f64(-1.0 / 1_307_674_368_000.0)
        + x2.clone() * T::from_f64(1.0 / 355_687_428_096_000.0);
    let q4 = T::from_f64(-1.0 / 121_645_100_408_832_000.0)
        + x2.clone() * T::from_f64(1.0 / 51_090_942_171_709_440_000.0);

    let r0 = q0 + x4.clone() * q1;
    let r1 = q2 + x4 * q3;
    let poly = r0 + x8.clone() * (r1 + x8 * q4);

    x.clone() + x * x2 * poly
}

impl<Wp, T> From<Lab<Wp, T>> for LabColorDiff<T>
where
    T: Real + One + Zero + Abs + Sqrt + Arithmetics + PartialCmp + Clone,
    T::Mask: LazySelect<T> + BitAnd<Output = T::Mask> + BitOr<Output = T::Mask>,
{
    #[inline]
    fn from(color: Lab<Wp, T>) -> Self {
        // Color difference calculation requires Lab and chroma components. This
        // function handles the conversion into those components which are then
        // passed to `get_ciede2000_difference()` where calculation is completed.
        let chroma = fast_hypot(color.a.clone(), color.b.clone());
        LabColorDiff {
            l: color.l,
            a: color.a,
            b: color.b,
            chroma,
        }
    }
}

impl<Wp, T> From<Lch<Wp, T>> for LabColorDiff<T>
where
    T: Clone,
    Lch<Wp, T>: IntoColorUnclamped<Lab<Wp, T>>,
{
    #[inline]
    fn from(color: Lch<Wp, T>) -> Self {
        let chroma = color.chroma.clone();
        let Lab { l, a, b, .. } = color.into_color_unclamped();

        LabColorDiff { l, a, b, chroma }
    }
}

/// Non-inlined CIEDE2000 entry point for [`Lab`] pairs so caller loops avoid
/// spilling intermediate [`LabColorDiff`] structs across the call boundary.
#[inline(never)]
pub(crate) fn get_ciede2000_lab_difference<Wp, T>(this: Lab<Wp, T>, other: Lab<Wp, T>) -> T
where
    T: Real
        + RealAngle
        + One
        + Zero
        + Trigonometry
        + Abs
        + Sqrt
        + Exp
        + Arithmetics
        + PartialCmp
        + Clone,
    T::Mask: LazySelect<T> + BitAnd<Output = T::Mask> + BitOr<Output = T::Mask>,
{
    get_ciede2000_difference(this.into(), other.into())
}

/// Non-inlined CIEDE2000 entry point for [`Lch`] pairs so caller loops avoid
/// spilling intermediate [`LabColorDiff`] structs across the call boundary.
#[inline(never)]
pub(crate) fn get_ciede2000_lch_difference<Wp, T>(this: Lch<Wp, T>, other: Lch<Wp, T>) -> T
where
    T: Real
        + RealAngle
        + One
        + Zero
        + Trigonometry
        + Abs
        + Sqrt
        + Exp
        + Arithmetics
        + PartialCmp
        + Clone,
    T::Mask: LazySelect<T> + BitAnd<Output = T::Mask> + BitOr<Output = T::Mask>,
    Lch<Wp, T>: IntoColorUnclamped<Lab<Wp, T>>,
{
    get_ciede2000_difference(this.into(), other.into())
}

/// Calculate the CIEDE2000 color difference for two colors in Lab color space.
/// There is a "just noticeable difference" between two colors when the delta E
/// is roughly greater than 1. Thus, the color difference is more suited for
/// calculating small distances between colors as opposed to large differences.
#[rustfmt::skip]
#[inline(always)]
pub(crate) fn get_ciede2000_difference<T>(this: LabColorDiff<T>, other: LabColorDiff<T>) -> T
where
    T: Real
        + RealAngle
        + One
        + Zero
        + Trigonometry
        + Abs
        + Sqrt
        + Exp
        + Arithmetics
        + PartialCmp
        + Clone,
    T::Mask: LazySelect<T> + BitAnd<Output = T::Mask> + BitOr<Output = T::Mask>,
{
    let zero = T::zero();
    let one = T::one();
    let half = T::from_f64(0.5);
    let c_bar = (this.chroma + other.chroma) * &half;
    let c_bar_pow_seven = pow7(c_bar);
    let twenty_five_pow_seven = T::from_f64(6103515625.0);
    let pi_over_180 = T::from_f64(core::f64::consts::PI / 180.0);

    let g = half.clone()
        * (one.clone() - (c_bar_pow_seven.clone() / (c_bar_pow_seven + &twenty_five_pow_seven)).sqrt());
    let one_plus_g = one.clone() + g;
    let a_one_prime = this.a * &one_plus_g;
    let a_two_prime = other.a * one_plus_g;
    let c_one_prime = fast_hypot(a_one_prime.clone(), this.b.clone());
    let c_two_prime = fast_hypot(a_two_prime.clone(), other.b.clone());

    let calc_h_prime = |b: T, a_prime: T| -> T {
        lazy_select! {
            if b.eq(&zero) & a_prime.eq(&zero) => zero.clone(),
            else => {
                let result = T::radians_to_degrees(b.atan2(a_prime));
                lazy_select! {
                    if result.lt(&zero) => result.clone() + T::from_f64(360.0),
                    else => result.clone(),
                }
            },
        }
    };
    let h_one_prime = calc_h_prime(this.b, a_one_prime);
    let h_two_prime = calc_h_prime(other.b, a_two_prime);

    let h_prime_diff = h_two_prime.clone() - &h_one_prime;
    let h_prime_abs_diff = h_prime_diff.clone().abs();

    let wrapped_diff = h_two_prime.lt_eq(&h_one_prime).select(
        h_prime_diff.clone() + T::from_f64(360.0),
        h_prime_diff.clone() - T::from_f64(360.0),
    );
    let nonzero_delta_h = h_prime_abs_diff
        .gt(&T::from_f64(180.0))
        .select(wrapped_diff, h_prime_diff);
    let delta_h_prime = (c_one_prime.eq(&zero) | c_two_prime.eq(&zero))
        .select(zero.clone(), nonzero_delta_h);

    let delta_big_h_prime = T::from_f64(2.0)
        * (c_one_prime.clone() * &c_two_prime).sqrt()
        * sin_half_pi(delta_h_prime * T::from_f64(core::f64::consts::PI / 360.0));
    let h_prime_sum = h_one_prime + h_two_prime;
    let h_bar_nonzero = h_prime_abs_diff
        .gt(&T::from_f64(180.0))
        .select(h_prime_sum.clone() + T::from_f64(360.0), h_prime_sum.clone())
        * &half;
    let h_bar_prime = (c_one_prime.eq(&zero) | c_two_prime.eq(&zero))
        .select(h_prime_sum, h_bar_nonzero);

    let l_bar = (this.l.clone() + &other.l) * &half;
    let c_bar_prime = (c_one_prime.clone() + &c_two_prime) * half;

    // Evaluate:
    //   T = 1 - 0.17*cos(h - 30°) + 0.24*cos(2h) + 0.32*cos(3h + 6°) - 0.20*cos(4h - 63°)
    // from a single sin_cos(h_bar' * pi / 180) using exact multiple-angle identities.
    let (s1, c1) = (h_bar_prime.clone() * pi_over_180).sin_cos();
    let c2 = c1.clone() * &c1 - s1.clone() * &s1;
    let s2 = (s1.clone() + &s1) * &c1;
    let c3 = c2.clone() * &c1 - s2.clone() * &s1;
    let s3 = s2.clone() * &c1 + c2.clone() * &s1;
    let c4 = c2.clone() * &c2 - s2.clone() * &s2;
    let s4 = (s2.clone() + &s2) * &c2;
    let t: T = one.clone()
        - (T::from_f64(0.14722431864335458) * c1 + T::from_f64(0.085) * s1)
        + T::from_f64(0.24) * c2
        + (T::from_f64(0.3182470065178475) * c3 - T::from_f64(0.03344910824564911) * s3)
        - (T::from_f64(0.09079809994790937) * c4 + T::from_f64(0.17820130483767357) * s4);

    let l_bar_minus_50 = l_bar - T::from_f64(50.0);
    let l_bar_minus_50_sq = l_bar_minus_50.clone() * &l_bar_minus_50;
    let s_l = one.clone()
        + (T::from_f64(0.015) * &l_bar_minus_50_sq)
            / (l_bar_minus_50_sq + T::from_f64(20.0)).sqrt();
    let s_c = one.clone() + T::from_f64(0.045) * &c_bar_prime;
    let s_h = one + T::from_f64(0.015) * &c_bar_prime * t;

    let h_term = (h_bar_prime - T::from_f64(275.0)) * T::from_f64(1.0 / 25.0);
    let h_term_sq = h_term.clone() * &h_term;
    // When u^2 >= 44, |r_t * delta_c * delta_h| / (dl^2 + dc^2 + dh^2) <= (pi/3) * exp(-44) < 1e-19
    // (< 0.001 ULP in f64 and well below f32 underflow), so the rotation term is zero.
    let r_t = lazy_select! {
        if h_term_sq.gt_eq(&T::from_f64(44.0)) => zero,
        else => {
            // 2 * (30 * exp(-u^2)) * (pi / 180) = (pi / 3) * exp(-u^2) in [0, pi/3].
            let two_delta_theta_rad =
                T::from_f64(core::f64::consts::FRAC_PI_3) * (-h_term_sq.clone()).exp();
            let c_bar_prime_pow_seven = pow7(c_bar_prime);
            let r_c: T = T::from_f64(2.0)
                * (c_bar_prime_pow_seven.clone()
                    / (c_bar_prime_pow_seven + twenty_five_pow_seven))
                .sqrt();
            -r_c * sin_half_pi(two_delta_theta_rad)
        },
    };

    let delta_l = (other.l - this.l) / s_l;
    let delta_c = (c_two_prime - c_one_prime) / s_c;
    let delta_h = delta_big_h_prime / s_h;

    (delta_l.clone() * &delta_l
        + delta_c.clone() * &delta_c
        + delta_h.clone() * &delta_h
        + r_t * delta_c * delta_h)
        .sqrt()
}

/// Calculate the distance between two colors as if they were coordinates in
/// Euclidean space.
///
/// Euclidean distance is not always a good measurement of visual color
/// difference, depending on the color space. Some spaces, like [`Lab`] and
/// [`Oklab`][crate::Oklab], will give a fairly uniform result, while other
/// spaces, such as [`Rgb`][crate::rgb::Rgb], will give much less uniform
/// results. Despite that, it's still appropriate for some applications.
pub trait EuclideanDistance: Sized {
    /// The type for the distance value.
    type Scalar;

    /// Calculate the Euclidean distance from `self` to `other`.
    #[must_use]
    fn distance(self, other: Self) -> Self::Scalar
    where
        Self::Scalar: Sqrt,
    {
        self.distance_squared(other).sqrt()
    }

    /// Calculate the squared Euclidean distance from `self` to `other`.
    ///
    /// This is typically a faster option than [`Self::distance`] for some
    /// cases, such as when comparing two distances.
    #[must_use]
    fn distance_squared(self, other: Self) -> Self::Scalar;
}

/// Calculate and check the WCAG 2.1 relative contrast and relative luminance.
///
/// W3C's Web Content Accessibility Guidelines (WCAG) 2.1 suggest a method to
/// calculate accessible contrast ratios of text and background colors for those
/// with low vision or color vision deficiencies, and for contrast of colors
/// used in user interface graphics objects.
///
/// These criteria come with a couple of caveats:
/// * sRGB is assumed as the presentation color space, which is why it's only
///   implemented for a limited set of [`Rgb`][crate::rgb::Rgb] and
///   [`Luma`][crate::Luma] spaces.
/// * The contrast ratio is not considered entirely consistent with the
///   perceived contrast. WCAG 3.x is supposed to provide a better measurement.
///
/// Because of the inconsistency with perceived contrast, these methods are more
/// suitable as hints and for mechanical verification of standards compliance,
/// than for accurate analysis. Remember to not only rely on the numbers, but to
/// also test your interfaces with actual people in actual situations for the
/// best results.
///
/// The following example checks the contrast ratio of two colors in sRGB
/// format:
///
/// ```rust
/// use std::str::FromStr;
/// use palette::{Srgb, color_difference::Wcag21RelativeContrast};
/// # fn main() -> Result<(), palette::rgb::FromHexError> {
///
/// // the rustdoc "DARK" theme background and text colors
/// let background: Srgb<f32> = Srgb::from(0x353535).into_format();
/// let foreground = Srgb::from_str("#ddd")?;
///
/// assert!(background.has_enhanced_contrast_text(foreground));
/// # Ok(())
/// # }
/// ```
pub trait Wcag21RelativeContrast: Sized {
    /// The scalar type used for luminance and contrast.
    type Scalar: Real
        + Add<Self::Scalar, Output = Self::Scalar>
        + Div<Self::Scalar, Output = Self::Scalar>
        + PartialCmp
        + MinMax;

    /// Returns the WCAG 2.1 [relative
    /// luminance](https://www.w3.org/TR/WCAG21/#dfn-relative-luminance) of
    /// `self`.
    ///
    /// The relative luminance is a value between 0 and 1, where 0 is the
    /// darkest black and 1 is the lightest white. This is the same as clamped
    /// [`LinLuma`], meaning that the typical implementation of this method
    /// would be `self.into_color()`.
    #[must_use]
    fn relative_luminance(self) -> LinLuma<D65, Self::Scalar>;

    /// Returns the WCAG 2.1 relative luminance contrast between `self` and
    /// `other`.
    ///
    /// A return value of, for example, 4 represents a contrast ratio of 4:1
    /// between the lightest and darkest of the two colors. The range is from
    /// 1:1 to 21:1, and a higher contrast ratio is generally desirable.
    ///
    /// This method is independent of the order of the colors, so
    /// `a.relative_contrast(b)` and `b.relative_contrast(a)` would return the
    /// same value.
    #[must_use]
    #[inline]
    fn relative_contrast(self, other: Self) -> Self::Scalar {
        let (min_luma, max_luma) = self
            .relative_luminance()
            .luma
            .min_max(other.relative_luminance().luma);

        (Self::Scalar::from_f64(0.05) + max_luma) / (Self::Scalar::from_f64(0.05) + min_luma)
    }

    /// Verify the contrast between two colors satisfies SC 1.4.3. Contrast is
    /// at least 4.5:1 (Level AA).
    ///
    /// This applies for meaningful text, such as body text. Font sizes of 18
    /// points or lager, or 14 points when bold, are considered large and can be
    /// checked with
    /// [`has_min_contrast_large_text`][Wcag21RelativeContrast::has_min_contrast_large_text]
    /// instead.
    ///
    /// [Success Criterion 1.4.3 Contrast (Minimum) (Level
    /// AA)](https://www.w3.org/WAI/WCAG21/Understanding/contrast-minimum)
    #[must_use]
    #[inline]
    fn has_min_contrast_text(self, other: Self) -> <Self::Scalar as HasBoolMask>::Mask {
        self.relative_contrast(other)
            .gt_eq(&Self::Scalar::from_f64(4.5))
    }

    /// Verify the contrast between two colors satisfies SC 1.4.3 for large
    /// text. Contrast is at least 3:1 (Level AA).
    ///
    /// This applies for meaningful large text, such as headings. Font sizes of
    /// 18 points or lager, or 14 points when bold, are considered large.
    ///
    /// [Success Criterion 1.4.3 Contrast (Minimum) (Level
    /// AA)](https://www.w3.org/WAI/WCAG21/Understanding/contrast-minimum)
    #[must_use]
    #[inline]
    fn has_min_contrast_large_text(self, other: Self) -> <Self::Scalar as HasBoolMask>::Mask {
        self.relative_contrast(other)
            .gt_eq(&Self::Scalar::from_f64(3.0))
    }

    /// Verify the contrast between two colors satisfies SC 1.4.6. Contrast is
    /// at least 7:1 (Level AAA).
    ///
    /// This applies for meaningful text, such as body text. Font sizes of 18
    /// points or lager, or 14 points when bold, are considered large and can be
    /// checked with
    /// [`has_enhanced_contrast_large_text`][Wcag21RelativeContrast::has_enhanced_contrast_large_text]
    /// instead.
    ///
    /// [Success Criterion 1.4.6 Contrast (Enhanced) (Level
    /// AAA)](https://www.w3.org/WAI/WCAG21/Understanding/contrast-enhanced)
    #[must_use]
    #[inline]
    fn has_enhanced_contrast_text(self, other: Self) -> <Self::Scalar as HasBoolMask>::Mask {
        self.relative_contrast(other)
            .gt_eq(&Self::Scalar::from_f64(7.0))
    }

    /// Verify the contrast between two colors satisfies SC 1.4.6 for large
    /// text. Contrast is at least 4.5:1 (Level AAA).
    ///
    /// This applies for meaningful large text, such as headings. Font sizes of
    /// 18 points or lager, or 14 points when bold, are considered large.
    ///
    /// [Success Criterion 1.4.6 Contrast (Enhanced) (Level
    /// AAA)](https://www.w3.org/WAI/WCAG21/Understanding/contrast-enhanced)
    #[must_use]
    #[inline]
    fn has_enhanced_contrast_large_text(self, other: Self) -> <Self::Scalar as HasBoolMask>::Mask {
        self.relative_contrast(other)
            .gt_eq(&Self::Scalar::from_f64(4.5))
    }

    /// Verify the contrast between two colors satisfies SC 1.4.11 for graphical
    /// objects. Contrast is at least 3:1 (Level AA).
    ///
    /// This applies for any graphical object that aren't text, such as
    /// meaningful images and interactive user interface elements.
    ///
    /// [Success Criterion 1.4.11 Non-text Contrast (Level
    /// AA)](https://www.w3.org/WAI/WCAG21/Understanding/non-text-contrast.html)
    #[must_use]
    #[inline]
    fn has_min_contrast_graphics(self, other: Self) -> <Self::Scalar as HasBoolMask>::Mask {
        self.relative_contrast(other)
            .gt_eq(&Self::Scalar::from_f64(3.0))
    }
}

/// Calculate a combination of Euclidean and Manhattan/City-block distance
/// between two colors.
///
/// The HyAB distance was suggested as an alternative to CIEDE2000 for large
/// color differences in [Distance metrics for very large color
/// differences](http://markfairchild.org/PDFs/PAP40.pdf) (in [Color Res Appl.
/// 2019;1–16](https://doi.org/10.1002/col.22451)) by Saeedeh Abasi, Mohammad
/// Amani Tehran and Mark D. Fairchild. It's originally meant for [CIE L\*a\*b\*
/// (CIELAB)][crate::Lab], but this trait is also implemented for other color
/// spaces that have similar semantics, although **without the same quality
/// guarantees**.
///
/// The hybrid distance is the sum of the absolute lightness difference and the
/// distance on the chroma plane. This makes the lightness and chroma
/// differences more independent from each other, which is meant to correspond
/// more to how humans perceive the two qualities.
pub trait HyAb {
    /// The type for the distance value.
    type Scalar;

    /// Calculate the hybrid distance between `self` and `other`.
    ///
    /// This returns the sum of the absolute lightness difference and the
    /// distance on the chroma plane.
    #[must_use]
    fn hybrid_distance(self, other: Self) -> Self::Scalar;
}

/// Calculate the Δ*E* color difference between two colors.
///
/// This represents the original Δ*E* formula for a color space. It's often a
/// Euclidean distance for perceptually uniform color spaces and may not always
/// be the best option. See the [`color_difference`](self) module for more
/// details and options.
pub trait DeltaE {
    /// The type for the distance value.
    type Scalar;

    /// Calculate the Δ*E* color difference metric for `self` and `other`,
    /// according to the color space's specification.
    #[must_use]
    fn delta_e(self, other: Self) -> Self::Scalar;
}

/// Calculate the Δ*E'* (improved Δ*E*) color difference between two colors.
///
/// The Δ*E'* uses the output of [`DeltaE`] and enhances it according to *Power
/// functions improving the performance of color-difference formulas* by Huang
/// et al. Only spaces with specified coefficients implement this trait.
pub trait ImprovedDeltaE: DeltaE {
    /// Calculate the Δ*E'* (improved Δ*E*) color difference metric for `self`
    /// and `other`, according to the color space's specification and later
    /// improvements by Huang et al.
    #[must_use]
    fn improved_delta_e(self, other: Self) -> Self::Scalar;
}

#[cfg(feature = "approx")]
#[cfg(test)]
mod test {
    use core::str::FromStr;

    use super::{HyAb, Wcag21RelativeContrast};
    use crate::{FromColor, Lab, Srgb};

    #[test]
    fn relative_contrast() {
        let white = Srgb::new(1.0f32, 1.0, 1.0);
        let black = Srgb::new(0.0, 0.0, 0.0);

        assert_relative_eq!(white.relative_contrast(white), 1.0);
        assert_relative_eq!(white.relative_contrast(black), 21.0);
        assert_relative_eq!(
            white.relative_contrast(black),
            black.relative_contrast(white)
        );

        let c1 = Srgb::from_str("#600").unwrap();

        assert_relative_eq!(c1.relative_contrast(white), 13.41, epsilon = 0.01);
        assert_relative_eq!(c1.relative_contrast(black), 1.56, epsilon = 0.01);

        assert!(c1.has_min_contrast_text(white));
        assert!(c1.has_min_contrast_large_text(white));
        assert!(c1.has_enhanced_contrast_text(white));
        assert!(c1.has_enhanced_contrast_large_text(white));
        assert!(c1.has_min_contrast_graphics(white));

        assert!(!c1.has_min_contrast_text(black));
        assert!(!c1.has_min_contrast_large_text(black));
        assert!(!c1.has_enhanced_contrast_text(black));
        assert!(!c1.has_enhanced_contrast_large_text(black));
        assert!(!c1.has_min_contrast_graphics(black));

        let c1 = Srgb::from_str("#066").unwrap();

        assert_relative_eq!(c1.relative_contrast(white), 6.79, epsilon = 0.01);
        assert_relative_eq!(c1.relative_contrast(black), 3.09, epsilon = 0.01);

        let c1 = Srgb::from_str("#9f9").unwrap();

        assert_relative_eq!(c1.relative_contrast(white), 1.22, epsilon = 0.01);
        assert_relative_eq!(c1.relative_contrast(black), 17.11, epsilon = 0.01);
    }

    #[test]
    fn hyab() {
        // From https://github.com/Evercoder/culori/blob/cd1fe08a12fa9ddfcf6b2e82914733d23ac117d0/test/difference.test.js#L186
        let red = Lab::<_, f64>::from_color(Srgb::from(0xff0000).into_linear());
        let green = Lab::<_, f64>::from_color(Srgb::from(0x008000).into_linear());
        assert_relative_eq!(
            red.hybrid_distance(green),
            139.93576718451553,
            epsilon = 0.000001
        );
    }

    #[test]
    fn ciede2000_fast_hypot_edge_cases() {
        use super::fast_hypot;

        // Normal range (fast path)
        assert_relative_eq!(fast_hypot(3.0_f64, 4.0_f64), 5.0_f64, epsilon = 1e-15);
        assert_relative_eq!(fast_hypot(3.0_f32, 4.0_f32), 5.0_f32, epsilon = 1e-6);

        // Zero inputs (scaled fallback)
        assert_eq!(fast_hypot(0.0_f64, 0.0_f64), 0.0_f64);
        assert_eq!(fast_hypot(0.0_f32, 0.0_f32), 0.0_f32);

        // Overflow-safe large inputs (scaled fallback)
        assert_relative_eq!(
            fast_hypot(3e200_f64, 4e200_f64),
            5e200_f64,
            max_relative = 1e-15
        );
        assert_relative_eq!(
            fast_hypot(3e30_f32, 4e30_f32),
            5e30_f32,
            max_relative = 1e-6
        );

        // Underflow-safe tiny inputs (scaled fallback)
        assert_relative_eq!(
            fast_hypot(3e-200_f64, 4e-200_f64),
            5e-200_f64,
            epsilon = 0.0,
            max_relative = 1e-15
        );
        assert_relative_eq!(
            fast_hypot(3e-25_f32, 4e-25_f32),
            5e-25_f32,
            epsilon = 0.0,
            max_relative = 1e-6
        );

        // Infinity and NaN (IEEE-754 hypot semantics)
        assert_eq!(fast_hypot(f64::INFINITY, 1.0_f64), f64::INFINITY);
        assert_eq!(fast_hypot(f64::NEG_INFINITY, f64::NAN), f64::INFINITY);
        assert_eq!(fast_hypot(f64::INFINITY, f64::NAN), f64::INFINITY);
        assert_eq!(fast_hypot(f64::NAN, f64::INFINITY), f64::INFINITY);
        assert_eq!(fast_hypot(f64::NAN, f64::NEG_INFINITY), f64::INFINITY);
        assert!(fast_hypot(f64::NAN, 1.0_f64).is_nan());
        assert!(fast_hypot(0.0_f64, f64::NAN).is_nan());
        assert!(fast_hypot(f64::NAN, 0.0_f64).is_nan());
    }

    #[test]
    fn ciede2000_helpers_accuracy() {
        use super::{pow7, sin_half_pi};

        assert_relative_eq!(pow7(2.5_f64), 2.5_f64.powi(7), max_relative = 1e-15);
        assert_relative_eq!(pow7(25.0_f64), 6103515625.0_f64, epsilon = 1e-6);

        for i in -100..=100 {
            let x = core::f64::consts::FRAC_PI_2 * (i as f64) / 100.0;
            assert_relative_eq!(sin_half_pi(x), x.sin(), epsilon = 1e-15);
            let x32 = x as f32;
            assert_relative_eq!(sin_half_pi(x32), x32.sin(), epsilon = 1e-6);
        }
        assert_eq!(sin_half_pi(0.0_f64), 0.0_f64);
    }

    #[test]
    fn ciede2000_reference_pairs() {
        use super::Ciede2000;
        use crate::{convert::FromColorUnclamped, white_point::D65, Lch};

        // Selected Sharma et al. (2005) CIEDE2000 pairs exercising blue rotation
        // (~275 deg), zero-chroma achromatic pairs, near-180 deg wraparound,
        // and general chromatic differences.
        let cases: [([f64; 3], [f64; 3], f64); 6] = [
            ([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485], 2.0425),
            ([50.0, 0.0, 0.0], [50.0, -1.0, 2.0], 2.3669),
            ([50.0, 2.49, -0.001], [50.0, -2.49, 0.0011], 7.2195),
            ([50.0, 2.5, 0.0], [73.0, 25.0, -18.0], 27.1492),
            (
                [60.2574, -34.0099, 36.2677],
                [60.4626, -34.1751, 39.4387],
                1.2644,
            ),
            (
                [22.7233, 20.0904, -46.694],
                [23.0331, 14.973, -42.5619],
                2.0373,
            ),
        ];

        for (lhs, rhs, expected) in cases {
            let c1 = Lab::<D65, f64>::new(lhs[0], lhs[1], lhs[2]);
            let c2 = Lab::<D65, f64>::new(rhs[0], rhs[1], rhs[2]);
            assert_relative_eq!(c1.difference(c2), expected, epsilon = 0.0001);
            assert_relative_eq!(c1.difference(c1), 0.0, epsilon = 1e-12);

            let lch1 = Lch::<D65, f64>::from_color_unclamped(c1);
            let lch2 = Lch::<D65, f64>::from_color_unclamped(c2);
            assert_relative_eq!(lch1.difference(lch2), expected, epsilon = 0.0001);
        }

        // Identical achromatic black
        let black = Lab::<D65, f64>::new(0.0, 0.0, 0.0);
        assert_eq!(black.difference(black), 0.0);

        // Hue near 275 deg (peak blue rotation, u^2 ~ 0) vs hue near 60 deg (u^2 > 44 cutoff)
        let yellow1 = Lab::<D65, f64>::new(70.0, 20.0, 40.0);
        let yellow2 = Lab::<D65, f64>::new(72.0, 25.0, 35.0);
        assert!(yellow1.difference(yellow2) > 0.0);
        assert_relative_eq!(
            yellow1.difference(yellow2),
            yellow2.difference(yellow1),
            epsilon = 1e-12
        );
    }

    #[cfg(feature = "wide")]
    #[test]
    fn ciede2000_wide_simd_parity() {
        use super::{fast_hypot, Ciede2000};
        use crate::white_point::D65;

        let l1 = [50.0_f64, 50.0, 60.2574, 22.7233];
        let a1 = [0.0_f64, 2.6772, -34.0099, 20.0904];
        let b1 = [0.0_f64, -79.7751, 36.2677, -46.6940];
        let l2 = [50.0_f64, 50.0, 60.4626, 23.0331];
        let a2 = [-1.0_f64, 0.0, -34.1751, 14.9730];
        let b2 = [2.0_f64, -82.7485, 39.4387, -42.5619];

        let w1 = Lab::<D65, wide::f64x4>::new(l1.into(), a1.into(), b1.into());
        let w2 = Lab::<D65, wide::f64x4>::new(l2.into(), a2.into(), b2.into());
        let wide_res: [f64; 4] = w1.difference(w2).into();

        for i in 0..4 {
            let s1 = Lab::<D65, f64>::new(l1[i], a1[i], b1[i]);
            let s2 = Lab::<D65, f64>::new(l2[i], a2[i], b2[i]);
            assert_relative_eq!(wide_res[i], s1.difference(s2), epsilon = 1e-12);
        }

        // Mixed-lane fast_hypot exercising normal, zero, overflow-risk, and underflow-risk lanes
        let hx = wide::f64x4::from([3.0, 0.0, 3e200, 3e-200]);
        let hy = wide::f64x4::from([4.0, 0.0, 4e200, 4e-200]);
        let hr: [f64; 4] = fast_hypot(hx, hy).into();
        assert_relative_eq!(hr[0], 5.0, max_relative = 1e-15);
        assert_eq!(hr[1], 0.0);
        assert_relative_eq!(hr[2], 5e200, max_relative = 1e-15);
        assert_relative_eq!(hr[3], 5e-200, epsilon = 0.0, max_relative = 1e-15);
    }
}
