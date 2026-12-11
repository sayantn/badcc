//! C target ABI configuration (`CHAR_BIT == 8`).
//!
//! `float` is IEEE 754 `f32` and `double` is IEEE 754 `f64` on all targets.
#![warn(clippy::missing_const_for_fn)]

use std::error::Error;
use std::{fmt, mem};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endian {
    Little,
    Big,
}

/// C integer conversion rank.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum IntRank {
    Char,
    Short,
    Int,
    Long,
    LongLong,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
enum Pow2 {
    B1 = 1,
    B2 = 2,
    B4 = 4,
    B8 = 8,
    B16 = 16,
}

/// Statically power-of-two byte size or alignment (`1..=16` bytes, `8..=128` bits).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct Size(Pow2);

impl Size {
    pub const B1: Self = Self(Pow2::B1);
    pub const B2: Self = Self(Pow2::B2);
    pub const B4: Self = Self(Pow2::B4);
    pub const B8: Self = Self(Pow2::B8);
    pub const B16: Self = Self(Pow2::B16);

    pub const fn try_from_bytes(bytes: u8) -> Option<Self> {
        if bytes.is_power_of_two() && bytes <= Self::B16.bytes() {
            // SAFETY: `bytes` is a power of two in `1..=16`, matching a valid `Pow2`
            // discriminant, and `Size` is `#[repr(transparent)]` over `#[repr(u8)]` `Pow2`.
            Some(unsafe { mem::transmute::<u8, Self>(bytes) })
        } else {
            None
        }
    }

    /// # Panics
    /// Panics if `bytes` is not a power of two in `1..=16`.
    pub const fn from_bytes(bytes: u8) -> Self {
        Self::try_from_bytes(bytes).expect("size must be a power of two in 1..=16 bytes")
    }

    pub const fn try_from_bits(bits: u8) -> Option<Self> {
        if bits.is_power_of_two() && bits >= 8 {
            // SAFETY: Every `u8` power of two >= 8 is in `{8, 16, 32, 64, 128}`, so
            // `bits >> 3` is in `{1, 2, 4, 8, 16}`, matching a valid `Pow2` discriminant.
            Some(unsafe { mem::transmute::<u8, Self>(bits >> 3) })
        } else {
            None
        }
    }

    /// # Panics
    /// Panics if `bits` is not a power of two in `8..=128`.
    pub const fn from_bits(bits: u8) -> Self {
        Self::try_from_bits(bits).expect("size must be a power of two in 8..=128 bits")
    }

    pub const fn bytes(self) -> u8 {
        self.0 as u8
    }

    pub const fn bits(self) -> u8 {
        self.bytes() * 8
    }

    /// Returns `true` if `self` is a multiple of `align` (for powers of two, `self >= align`).
    pub const fn is_multiple_of(self, align: Self) -> bool {
        self.bytes() >= align.bytes()
    }

    pub const fn shift(self) -> u8 {
        128 - self.bits()
    }

    pub const fn mask(self) -> u128 {
        u128::MAX >> self.shift()
    }

    pub const fn sign_bit(self) -> u128 {
        1 << (self.bits() - 1)
    }

    pub const fn unsigned_max(self) -> u128 {
        self.mask()
    }

    pub const fn signed_min(self) -> i128 {
        i128::MIN >> self.shift()
    }

    pub const fn signed_max(self) -> i128 {
        i128::MAX >> self.shift()
    }
}

const fn max_size(a: Size, b: Size) -> Size {
    if a.bytes() >= b.bytes() { a } else { b }
}

/// Validated byte size and alignment of a scalar type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypeLayout {
    size: Size,
    align: Size,
}

impl TypeLayout {
    pub const CHAR: Self = Self::natural(Size::B1);

    /// Constructs a layout, verifying `size` is a multiple of `align`.
    ///
    /// # Panics
    /// Panics if `align > size`.
    pub const fn new(size: Size, align: Size) -> Self {
        assert!(size.is_multiple_of(align));
        Self { size, align }
    }

    /// Constructs a naturally aligned layout (`align == size`).
    pub const fn natural(size: Size) -> Self {
        Self { size, align: size }
    }

    pub const fn size(self) -> Size {
        self.size
    }

    pub const fn align(self) -> Size {
        self.align
    }
}

/// Validation failure returned by [`TargetOptionsBuilder::try_build`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetError {
    InvalidShort,
    InvalidInt,
    InvalidLong,
    InvalidLongLong,
    InvalidPointer,
    InvalidFloatAlign,
    InvalidDoubleAlign,
    InvalidWchar,
    InvalidSizeRank,
    InvalidPtrdiffRank,
}

impl TargetError {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidShort => "`short` must be in 2..=16 bytes",
            Self::InvalidInt => "`int` must be in short..=16 bytes",
            Self::InvalidLong => "`long` must be in max(4, int)..=16 bytes",
            Self::InvalidLongLong => "`long long` must be in max(8, long)..=16 bytes",
            Self::InvalidPointer => "pointer must be in 2..=16 bytes",
            Self::InvalidFloatAlign => "`float` alignment must be at most 4 bytes",
            Self::InvalidDoubleAlign => "`double` alignment must be at most 8 bytes",
            Self::InvalidWchar => "`wchar_t` must be at most 4 bytes",
            Self::InvalidSizeRank => "`size_t` must be at least as wide as a pointer",
            Self::InvalidPtrdiffRank => "`ptrdiff_t` must be at least as wide as a pointer",
        }
    }
}

impl fmt::Display for TargetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Error for TargetError {}

/// Unvalidated target configuration. Construct directly or via `..existing.to_builder()`,
/// then call [`Self::build`] or [`Self::try_build`] to produce a validated [`TargetOptions`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetOptionsBuilder {
    pub endian: Endian,
    pub char_signed: bool,

    pub short: TypeLayout,
    pub int: TypeLayout,
    pub long: TypeLayout,
    pub long_long: TypeLayout,
    pub pointer: TypeLayout,

    pub float_align: Size,
    pub double_align: Size,

    pub wchar_rank: IntRank,
    pub wchar_signed: bool,
    pub size_rank: IntRank,
    pub ptrdiff_rank: IntRank,
}

impl TargetOptionsBuilder {
    const fn int_layout(self, rank: IntRank) -> TypeLayout {
        match rank {
            IntRank::Char => TypeLayout::CHAR,
            IntRank::Short => self.short,
            IntRank::Int => self.int,
            IntRank::Long => self.long,
            IntRank::LongLong => self.long_long,
        }
    }

    /// Validates all target ABI invariants and returns [`TargetOptions`].
    ///
    /// # Errors
    /// Returns a [`TargetError`] if any size, alignment, ordering, or typedef invariant fails.
    pub const fn try_build(self) -> Result<TargetOptions, TargetError> {
        if !in_range(self.short.size(), Size::B2, Size::B16) {
            return Err(TargetError::InvalidShort);
        }
        if !in_range(self.int.size(), self.short.size(), Size::B16) {
            return Err(TargetError::InvalidInt);
        }
        if !in_range(
            self.long.size(),
            max_size(self.int.size(), Size::B4),
            Size::B16,
        ) {
            return Err(TargetError::InvalidLong);
        }
        if !in_range(
            self.long_long.size(),
            max_size(self.long.size(), Size::B8),
            Size::B16,
        ) {
            return Err(TargetError::InvalidLongLong);
        }
        if !in_range(self.pointer.size(), Size::B2, Size::B16) {
            return Err(TargetError::InvalidPointer);
        }
        if !Size::B4.is_multiple_of(self.float_align) {
            return Err(TargetError::InvalidFloatAlign);
        }
        if !Size::B8.is_multiple_of(self.double_align) {
            return Err(TargetError::InvalidDoubleAlign);
        }
        if self.int_layout(self.wchar_rank).size().bytes() > Size::B4.bytes() {
            return Err(TargetError::InvalidWchar);
        }
        if self.int_layout(self.size_rank).size().bytes() < self.pointer.size().bytes() {
            return Err(TargetError::InvalidSizeRank);
        }
        if self.int_layout(self.ptrdiff_rank).size().bytes() < self.pointer.size().bytes() {
            return Err(TargetError::InvalidPtrdiffRank);
        }

        Ok(TargetOptions(self))
    }

    /// Validates all target ABI invariants and returns [`TargetOptions`].
    ///
    /// # Panics
    /// Panics if any invariant checked by [`Self::try_build`] fails.
    pub const fn build(self) -> TargetOptions {
        match self.try_build() {
            Ok(opts) => opts,
            Err(err) => panic!("{}", err.as_str()),
        }
    }
}

/// Validated, immutable C target ABI configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetOptions(TargetOptionsBuilder);

impl TargetOptions {
    /// x86-64 System V LP64 (Linux).
    pub const X86_64_LINUX: Self = TargetOptionsBuilder {
        endian: Endian::Little,
        char_signed: true,
        short: TypeLayout::natural(Size::B2),
        int: TypeLayout::natural(Size::B4),
        long: TypeLayout::natural(Size::B8),
        long_long: TypeLayout::natural(Size::B8),
        pointer: TypeLayout::natural(Size::B8),
        float_align: Size::B4,
        double_align: Size::B8,
        wchar_rank: IntRank::Int,
        wchar_signed: true,
        size_rank: IntRank::Long,
        ptrdiff_rank: IntRank::Long,
    }
    .build();

    /// AArch64 AAPCS64 LP64 (Linux).
    pub const AARCH64_LINUX: Self = TargetOptionsBuilder {
        char_signed: false,
        wchar_signed: false,
        ..Self::X86_64_LINUX.to_builder()
    }
    .build();

    /// x86-32 System V ILP32 (Linux).
    pub const X86_LINUX: Self = TargetOptionsBuilder {
        long: TypeLayout::natural(Size::B4),
        long_long: TypeLayout::new(Size::B8, Size::B4),
        pointer: TypeLayout::natural(Size::B4),
        double_align: Size::B4,
        wchar_rank: IntRank::Long,
        size_rank: IntRank::Int,
        ptrdiff_rank: IntRank::Int,
        ..Self::X86_64_LINUX.to_builder()
    }
    .build();

    /// x86-64 Windows LLP64 (MSVC ABI).
    pub const X86_64_WINDOWS: Self = TargetOptionsBuilder {
        long: TypeLayout::natural(Size::B4),
        wchar_rank: IntRank::Short,
        wchar_signed: false,
        size_rank: IntRank::LongLong,
        ptrdiff_rank: IntRank::LongLong,
        ..Self::X86_64_LINUX.to_builder()
    }
    .build();

    pub const fn to_builder(self) -> TargetOptionsBuilder {
        self.0
    }

    pub const fn endian(self) -> Endian {
        self.0.endian
    }

    pub const fn char_signed(self) -> bool {
        self.0.char_signed
    }

    pub const fn short(self) -> TypeLayout {
        self.0.short
    }

    pub const fn int(self) -> TypeLayout {
        self.0.int
    }

    pub const fn long(self) -> TypeLayout {
        self.0.long
    }

    pub const fn long_long(self) -> TypeLayout {
        self.0.long_long
    }

    pub const fn pointer(self) -> TypeLayout {
        self.0.pointer
    }

    pub const fn float(self) -> TypeLayout {
        TypeLayout::new(Size::B4, self.0.float_align)
    }

    pub const fn double(self) -> TypeLayout {
        TypeLayout::new(Size::B8, self.0.double_align)
    }

    pub const fn wchar_rank(self) -> IntRank {
        self.0.wchar_rank
    }

    pub const fn wchar_t(self) -> TypeLayout {
        self.0.int_layout(self.0.wchar_rank)
    }

    pub const fn wchar_signed(self) -> bool {
        self.0.wchar_signed
    }

    pub const fn size_rank(self) -> IntRank {
        self.0.size_rank
    }

    pub const fn size_t(self) -> TypeLayout {
        self.0.int_layout(self.0.size_rank)
    }

    pub const fn ptrdiff_rank(self) -> IntRank {
        self.0.ptrdiff_rank
    }

    pub const fn ptrdiff_t(self) -> TypeLayout {
        self.0.int_layout(self.0.ptrdiff_rank)
    }

    pub const fn int_layout(self, rank: IntRank) -> TypeLayout {
        self.0.int_layout(rank)
    }
}

const fn in_range(size: Size, min: Size, max: Size) -> bool {
    let b = size.bytes();
    min.bytes() <= b && b <= max.bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_conversions_and_limits() {
        for (bytes, size) in [
            (1, Size::B1),
            (2, Size::B2),
            (4, Size::B4),
            (8, Size::B8),
            (16, Size::B16),
        ] {
            assert_eq!(Size::try_from_bytes(bytes), Some(size));
            assert_eq!(Size::try_from_bits(bytes * 8), Some(size));
        }

        for bad in [0, 3, 5, 12, 32] {
            assert_eq!(Size::try_from_bytes(bad), None);
        }
        for bad in [0, 1, 4, 24, 96] {
            assert_eq!(Size::try_from_bits(bad), None);
        }

        assert_eq!(Size::B1.signed_min(), -128);
        assert_eq!(Size::B1.signed_max(), 127);
        assert_eq!(Size::B1.unsigned_max(), 255);
        assert_eq!(Size::B16.signed_min(), i128::MIN);
        assert_eq!(Size::B16.signed_max(), i128::MAX);
        assert_eq!(Size::B16.unsigned_max(), u128::MAX);
    }

    #[test]
    fn builder_validation() {
        let base = TargetOptions::X86_64_LINUX.to_builder();

        let bad_short = TargetOptionsBuilder {
            short: TypeLayout::CHAR,
            ..base
        };
        assert_eq!(bad_short.try_build(), Err(TargetError::InvalidShort));

        let bad_long = TargetOptionsBuilder {
            long: TypeLayout::natural(Size::B2),
            ..base
        };
        assert_eq!(bad_long.try_build(), Err(TargetError::InvalidLong));

        let bad_ll = TargetOptionsBuilder {
            long: TypeLayout::natural(Size::B16),
            long_long: TypeLayout::natural(Size::B8),
            ..base
        };
        assert_eq!(bad_ll.try_build(), Err(TargetError::InvalidLongLong));

        let bad_size_t = TargetOptionsBuilder {
            size_rank: IntRank::Int,
            ..base
        };
        assert_eq!(bad_size_t.try_build(), Err(TargetError::InvalidSizeRank));

        let bad_wchar = TargetOptionsBuilder {
            wchar_rank: IntRank::Long,
            ..base
        };
        assert_eq!(bad_wchar.try_build(), Err(TargetError::InvalidWchar));
    }
}
