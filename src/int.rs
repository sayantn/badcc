use std::cmp::Ordering;

use crate::Size;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TargetInt {
    raw: u64,
    size: Size,
    signed: bool,
}

impl TargetInt {
    pub const fn zero(size: Size, signed: bool) -> Self {
        Self {
            raw: 0,
            size,
            signed,
        }
    }

    pub const fn from_bool(val: bool, size: Size, signed: bool) -> Self {
        Self {
            raw: val as u64,
            size,
            signed,
        }
    }

    pub const fn from_u64_trunc(val: u64, size: Size, signed: bool) -> Self {
        Self {
            raw: val & size.mask(),
            size,
            signed,
        }
    }

    pub const fn from_i64_trunc(val: i64, size: Size, signed: bool) -> Self {
        Self {
            raw: val.cast_unsigned() & size.mask(),
            size,
            signed,
        }
    }

    pub const fn try_from_u64(val: u64, size: Size, signed: bool) -> Option<Self> {
        let max = if signed {
            size.signed_max().cast_unsigned()
        } else {
            size.unsigned_max()
        };
        if val <= max {
            Some(Self {
                raw: val,
                size,
                signed,
            })
        } else {
            None
        }
    }

    pub const fn try_from_i64(val: i64, size: Size, signed: bool) -> Option<Self> {
        if signed {
            if val >= size.signed_min() && val <= size.signed_max() {
                Some(Self {
                    raw: val.cast_unsigned() & size.mask(),
                    size,
                    signed: true,
                })
            } else {
                None
            }
        } else if val >= 0 && val.cast_unsigned() <= size.unsigned_max() {
            Some(Self {
                raw: val.cast_unsigned(),
                size,
                signed: false,
            })
        } else {
            None
        }
    }

    pub const fn size(self) -> Size {
        self.size
    }

    pub const fn is_signed(self) -> bool {
        self.signed
    }

    pub const fn raw(self) -> u64 {
        self.raw
    }

    pub const fn sign_extended(self) -> i64 {
        let shift = self.size.shift();
        (self.raw << shift).cast_signed() >> shift
    }

    pub const fn is_zero(self) -> bool {
        self.raw == 0
    }

    pub const fn is_negative(self) -> bool {
        self.signed && (self.raw & self.size.sign_bit()) != 0
    }

    /// C integer conversion to `(size, signed)` using two's-complement wrap on narrowing.
    pub const fn cast(self, size: Size, signed: bool) -> Self {
        let extended = if self.signed {
            self.sign_extended().cast_unsigned()
        } else {
            self.raw
        };
        Self::from_u64_trunc(extended, size, signed)
    }

    pub const fn overflowing_neg(self) -> (Self, bool) {
        let shift = self.size.shift();
        let (raw, ov) = if self.signed {
            let (res, ov) = (self.raw << shift).cast_signed().overflowing_neg();
            (res.cast_unsigned() >> shift, ov)
        } else {
            let (res, ov) = (self.raw << shift).overflowing_neg();
            (res >> shift, ov)
        };
        (Self { raw, ..self }, ov)
    }

    pub const fn overflowing_add(self, rhs: Self) -> (Self, bool) {
        assert!(self.size.bytes() == rhs.size.bytes() && self.signed == rhs.signed);

        let shift = self.size.shift();
        let (raw, ov) = if self.signed {
            let (res, ov) = (self.raw << shift)
                .cast_signed()
                .overflowing_add((rhs.raw << shift).cast_signed());
            (res.cast_unsigned() >> shift, ov)
        } else {
            let (res, ov) = (self.raw << shift).overflowing_add(rhs.raw << shift);
            (res >> shift, ov)
        };
        (Self { raw, ..self }, ov)
    }

    pub const fn overflowing_sub(self, rhs: Self) -> (Self, bool) {
        assert!(self.size.bytes() == rhs.size.bytes() && self.signed == rhs.signed);

        let shift = self.size.shift();
        let (raw, ov) = if self.signed {
            let (res, ov) = (self.raw << shift)
                .cast_signed()
                .overflowing_sub((rhs.raw << shift).cast_signed());
            (res.cast_unsigned() >> shift, ov)
        } else {
            let (res, ov) = (self.raw << shift).overflowing_sub(rhs.raw << shift);
            (res >> shift, ov)
        };
        (Self { raw, ..self }, ov)
    }

    pub const fn overflowing_mul(self, rhs: Self) -> (Self, bool) {
        assert!(self.size.bytes() == rhs.size.bytes() && self.signed == rhs.signed);

        let shift = self.size.shift();
        let (raw, ov) = if self.signed {
            let (res, ov) = (self.raw << shift)
                .cast_signed()
                .overflowing_mul(rhs.sign_extended());
            (res.cast_unsigned() >> shift, ov)
        } else {
            let (res, ov) = (self.raw << shift).overflowing_mul(rhs.raw);
            (res >> shift, ov)
        };
        (Self { raw, ..self }, ov)
    }

    /// # Errors
    /// Returns [`DivError::ByZero`] if `rhs == 0`, or [`DivError::SignedOverflow`] for `INT_MIN / -1`.
    pub const fn div(self, rhs: Self) -> Result<Self, DivError> {
        assert!(self.size.bytes() == rhs.size.bytes() && self.signed == rhs.signed);

        if rhs.is_zero() {
            return Err(DivError::ByZero);
        }
        let raw = if self.signed {
            let lhs_s = self.sign_extended();
            let rhs_s = rhs.sign_extended();
            if lhs_s == self.size.signed_min() && rhs_s == -1 {
                return Err(DivError::SignedOverflow);
            }
            (lhs_s / rhs_s).cast_unsigned() & self.size.mask()
        } else {
            self.raw / rhs.raw
        };
        Ok(Self { raw, ..self })
    }

    /// # Errors
    /// Returns [`DivError::ByZero`] if `rhs == 0`, or [`DivError::SignedOverflow`] for `INT_MIN % -1`.
    pub const fn rem(self, rhs: Self) -> Result<Self, DivError> {
        assert!(self.size.bytes() == rhs.size.bytes() && self.signed == rhs.signed);

        if rhs.is_zero() {
            return Err(DivError::ByZero);
        }
        let raw = if self.signed {
            let lhs_s = self.sign_extended();
            let rhs_s = rhs.sign_extended();
            if lhs_s == self.size.signed_min() && rhs_s == -1 {
                return Err(DivError::SignedOverflow);
            }
            (lhs_s % rhs_s).cast_unsigned() & self.size.mask()
        } else {
            self.raw % rhs.raw
        };
        Ok(Self { raw, ..self })
    }

    pub const fn overflowing_shl(self, rhs: Self) -> (Self, bool) {
        let bits = self.size.bits() as u64;
        let ov = rhs.raw >= bits;
        let amt = rhs.raw & (bits - 1);
        let raw = (self.raw << amt) & self.size.mask();
        (Self { raw, ..self }, ov)
    }

    pub const fn overflowing_shr(self, rhs: Self) -> (Self, bool) {
        let bits = self.size.bits() as u64;
        let ov = rhs.raw >= bits;
        let amt = rhs.raw & (bits - 1);
        let raw = if self.signed {
            (self.sign_extended() >> amt).cast_unsigned() & self.size.mask()
        } else {
            self.raw >> amt
        };
        (Self { raw, ..self }, ov)
    }

    pub const fn bitnot(self) -> Self {
        Self {
            raw: (!self.raw) & self.size.mask(),
            ..self
        }
    }

    pub const fn bitand(self, rhs: Self) -> Self {
        assert!(self.size.bytes() == rhs.size.bytes() && self.signed == rhs.signed);
        Self {
            raw: self.raw & rhs.raw,
            ..self
        }
    }

    pub const fn bitor(self, rhs: Self) -> Self {
        assert!(self.size.bytes() == rhs.size.bytes() && self.signed == rhs.signed);
        Self {
            raw: self.raw | rhs.raw,
            ..self
        }
    }

    pub const fn bitxor(self, rhs: Self) -> Self {
        assert!(self.size.bytes() == rhs.size.bytes() && self.signed == rhs.signed);
        Self {
            raw: self.raw ^ rhs.raw,
            ..self
        }
    }

    pub fn cmp_val(self, rhs: Self) -> Ordering {
        self.partial_cmp(&rhs).unwrap()
    }
}

impl PartialOrd for TargetInt {
    fn partial_cmp(&self, rhs: &Self) -> Option<Ordering> {
        if self.size != rhs.size || self.signed != rhs.signed {
            return None;
        }
        Some(if self.signed {
            self.sign_extended().cmp(&rhs.sign_extended())
        } else {
            self.raw.cmp(&rhs.raw)
        })
    }
}

/// Failure during target integer division or remainder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DivError {
    ByZero,
    /// `INT_MIN / -1` or `INT_MIN % -1` on a signed type.
    SignedOverflow,
}
