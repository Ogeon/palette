use ::wide::{f32x4, f32x8, f64x2, f64x4, CmpEq};

use super::*;
use crate::num::IntoScalarArray;

macro_rules! impl_angle_wide_float {
    ($($ty: ident),+) => {
        $(
            impl HalfRotation for $ty {
                #[inline]
                fn half_rotation() -> Self {
                    $ty::splat(180.0)
                }
            }

            impl FullRotation for $ty {
                #[inline]
                fn full_rotation() -> Self {
                    $ty::splat(360.0)
                }
            }

            impl RealAngle for $ty {
                #[inline]
                fn degrees_to_radians(self) -> Self {
                    self.to_radians()
                }

                #[inline]
                fn radians_to_degrees(self) -> Self {
                    self.to_degrees()
                }
            }

            impl AngleEq for $ty {
                #[inline]
                fn angle_eq(&self, other: &Self) -> Self {
                    self.normalize_unsigned_angle().cmp_eq(other.normalize_unsigned_angle())
                }
            }

            impl SignedAngle for $ty {
                #[inline]
                fn normalize_signed_angle(self) -> Self {
                    self.into_array().map(SignedAngle::normalize_signed_angle).into()
                }
            }

            impl UnsignedAngle for $ty {
                #[inline]
                fn normalize_unsigned_angle(self) -> Self {
                    use crate::{bool_mask::Select, num::PartialCmp};

                    let normalized = Self::from(
                        self.into_array().map(UnsignedAngle::normalize_unsigned_angle)
                    );
                    // Keep the existing zero fallback for non-finite lanes.
                    normalized.gt_eq(&Self::splat(0.0)).select(normalized, Self::splat(0.0))
                }
            }
        )+
    };
}

impl_angle_wide_float!(f32x4, f32x8, f64x2, f64x4);

#[cfg(test)]
mod test {
    use wide::f64x2;

    use crate::{angle::UnsignedAngle, bool_mask::BoolMask, num::PartialCmp};

    #[test]
    fn normalize_unsigned_angle() {
        // Regression test for https://github.com/Ogeon/palette/issues/473.
        let hue = f64x2::new([-1e-30_f64, -5e-324_f64]);
        let normalized = hue.normalize_unsigned_angle();
        assert!(normalized.lt(&f64x2::splat(360.0)).is_true());
        assert!(normalized.gt_eq(&f64x2::splat(0.0)).is_true());
    }

    #[test]
    fn normalize_mixed_rotations() {
        use crate::angle::SignedAngle;
        use wide::f32x4;

        let above = f32::from_bits(180.0f32.to_bits() + 1);
        let hue = f32x4::new([above, -180.0, 1e10, -1e10]);
        let signed: [f32; 4] = hue.normalize_signed_angle().into();
        let unsigned: [f32; 4] = hue.normalize_unsigned_angle().into();
        assert_eq!(signed, [above - 360.0, 180.0, -80.0, 80.0]);
        assert_eq!(unsigned, [above, 180.0, 280.0, 80.0]);
    }
}
