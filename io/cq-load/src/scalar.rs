use crate::Load;
use std::fmt;
use std::str::FromStr;

macro_rules! primitives {
    ($encoding:expr; $($ty:ty => $array:ident),* $(,)?) => {$ (
        impl Load for $ty {
            const KEY_ENCODING: Option<crate::set_manifest::KeyEncoding> = $encoding;
            // DECODE ?: primitive text parsing constructs host values for generic Load callers with unknown consumers.
            fn load(field: &str) -> Result<Self, String> {
                field.parse().map_err(|error: <$ty as FromStr>::Err| error.to_string())
            }

            #[cfg(feature = "parquet")]
            // DECODE ?: primitive Arrow loading is a generic boundary; identity arrays already contain logical values.
            fn load_arrow(column: &dyn arrow_array::Array) -> Result<Vec<Self>, crate::ColumnError> {
                if let Some(array) = column.as_any().downcast_ref::<arrow_array::$array>() {
                    crate::parquet_source::native_values(array.iter())
                } else {
                    // DECODE ?: primitive Arrow fallback parses logical values without downstream caller evidence.
                    crate::parquet_source::parse_arrow(column, Self::load)
                }
            }

            #[cfg(feature = "parquet")]
            fn load_arrow_into(
                column: &dyn arrow_array::Array,
                mut emit: impl FnMut(Self),
            ) -> Result<(), crate::ColumnError> {
                if let Some(array) = column.as_any().downcast_ref::<arrow_array::$array>() {
                    for (row, value) in array.iter().enumerate() {
                        emit(value.ok_or_else(|| crate::ColumnError::null(row))?);
                    }
                    Ok(())
                } else {
                    crate::parquet_source::parse_arrow_into(column, Self::load, emit)
                }
            }
        }
    )* };
}

primitives! { Some(crate::set_manifest::KeyEncoding::Boolean); bool => BooleanArray }
primitives! { Some(crate::set_manifest::KeyEncoding::Integer);
    i8 => Int8Array, i16 => Int16Array, i32 => Int32Array, i64 => Int64Array,
    u8 => UInt8Array, u16 => UInt16Array, u32 => UInt32Array, u64 => UInt64Array,
}
primitives! { None; f64 => Float64Array }

macro_rules! owned_strings {
    ($($ty:ty),* $(,)?) => {$ (
        impl Load for $ty {
            const KEY_ENCODING: Option<crate::set_manifest::KeyEncoding> =
                Some(crate::set_manifest::KeyEncoding::String);
            // DECODE ?: owned-string loading materializes source text for arbitrary Load consumers.
            fn load(field: &str) -> Result<Self, String> {
                Ok(field.into())
            }

            #[cfg(feature = "parquet")]
            // DECODE ?: owned-string Arrow loading reconstructs values through string_values for unrecorded consumers.
            fn load_arrow(column: &dyn arrow_array::Array) -> Result<Vec<Self>, crate::ColumnError> {
                crate::parquet_source::string_values(column, Self::load)
            }
        }
    )* };
}

owned_strings!(String, Box<str>, std::sync::Arc<str>, std::rc::Rc<str>);

/// Exact fixed-point value with an `i64` coefficient, compile-time scale and
/// declared precision (SQL `DECIMAL(PRECISION, SCALE)`): at most `PRECISION`
/// decimal digits, `SCALE` of them after the point, so the coefficient lies in
/// [`Decimal::MIN`]`..=`[`Decimal::MAX`] `= ±(10^PRECISION − 1)`.
/// `SCALE <= PRECISION <= 18` keeps that range inside `i64`; a precision
/// above 18 is a compile-time error. Every constructor establishes the range.
/// Its transparent representation is the signed, scaled coefficient, not a
/// floating-point approximation. Device layouts may retain these bytes directly.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Decimal<const SCALE: u32 = 2, const PRECISION: u32 = 18>(i64);

impl<const SCALE: u32, const PRECISION: u32> Decimal<SCALE, PRECISION> {
    /// The largest coefficient of the declared precision, `10^PRECISION − 1`.
    pub const MAX: Self = Self(match 10_i64.checked_pow(PRECISION) {
        Some(power) => power - 1,
        None => panic!("Decimal precision must be at most 18"),
    });
    /// The smallest coefficient of the declared precision, `−(10^PRECISION − 1)`.
    pub const MIN: Self = Self(-Self::MAX.0);

    /// The checked constructor: the scale is at most `PRECISION` and 18, and
    /// the coefficient has at most `PRECISION` digits.
    // DECODE ?: Decimal::from_scaled constructs a logical fixed-point value; this generic constructor has mixed callers.
    pub fn from_scaled(value: i64) -> Result<Self, String> {
        if SCALE > 18 {
            return Err("Decimal scale must be at most 18".into());
        }
        if SCALE > PRECISION {
            return Err("Decimal scale must be at most its precision".into());
        }
        if !(Self::MIN.0..=Self::MAX.0).contains(&value) {
            return Err("decimal exceeds its declared precision".into());
        }
        Ok(Self(value))
    }

    /// The decode constructor of the coefficient encoding.
    ///
    /// Input contract (not checked): `value` is [`Decimal::scaled`] of a valid
    /// `Decimal<SCALE, PRECISION>`, carried unchanged through an encoding (a
    /// device column or packed field). The encoder's `Decimal` established
    /// the precision, so decoding needs no check. Coefficients from any other
    /// source use [`Decimal::from_scaled`].
    // DECODE ?: Decimal::from_encoded_scaled reconstructs a logical decimal from its own encoding for mixed callers.
    pub const fn from_encoded_scaled(value: i64) -> Self {
        Self(value)
    }

    pub const fn scaled(self) -> i64 {
        self.0
    }

    #[cfg(feature = "parquet")]
    // DECODE ?: Decimal::rescale reconstructs a host Decimal from Arrow coefficient/scale without consumer facts.
    pub(crate) fn rescale(value: i128, scale: i8) -> Result<Self, String> {
        if SCALE > 18 {
            return Err("Decimal scale must be at most 18".into());
        }
        let difference = i64::from(SCALE) - i64::from(scale);
        let scaled = if difference >= 0 {
            let power = 10_i128
                .checked_pow(difference as u32)
                .ok_or("decimal scale overflow")?;
            value.checked_mul(power).ok_or("decimal overflow")?
        } else {
            let divisor = 10_i128
                .checked_pow((-difference) as u32)
                .ok_or("decimal scale overflow")?;
            if value % divisor != 0 {
                return Err(format!("decimal loses precision at scale {SCALE}"));
            }
            value / divisor
        };
        // DECODE ?: rescale wraps the adjusted coefficient as Decimal for its generic Arrow loader caller.
        Self::from_scaled(i64::try_from(scaled).map_err(|_| "decimal exceeds i64 range")?)
    }
}

/// The range view of a decimal is its coefficient: `lo..=hi` on a
/// `Decimal<SCALE>` column bounds the coefficient, in units of `10^−SCALE`.
impl<const SCALE: u32, const PRECISION: u32> crate::IntegerView for Decimal<SCALE, PRECISION> {
    #[inline]
    fn integer(&self) -> i128 {
        i128::from(self.0)
    }
}

/// IX-OrderKey: the derived order is the scaled coefficient's, so its `i64`
/// ordinal is the one order embedding (equal scale is part of the type).
impl<const SCALE: u32, const PRECISION: u32> cq_storage::OrderKey for Decimal<SCALE, PRECISION> {
    type Ordinal = u64;

    #[inline]
    fn ordinal(&self) -> u64 {
        cq_storage::OrderKey::ordinal(&self.0)
    }
}

impl<const SCALE: u32, const PRECISION: u32> cq_storage::scan::OrdinalDecode
    for Decimal<SCALE, PRECISION>
{
    const WIDTH: cq_storage::scan::Width = cq_storage::scan::Width::W64;
    fn from_ordinal(ordinal: u64) -> Self {
        Self(<i64 as cq_storage::scan::OrdinalDecode>::from_ordinal(
            ordinal,
        ))
    }
}

impl<const SCALE: u32, const PRECISION: u32> Load for Decimal<SCALE, PRECISION> {
    const KEY_ENCODING: Option<crate::set_manifest::KeyEncoding> =
        Some(crate::set_manifest::KeyEncoding::Decimal);
    // DECODE ?: Decimal::load parses a logical decimal for generic source, test, and user callers.
    fn load(field: &str) -> Result<Self, String> {
        if SCALE > 18 {
            return Err("Decimal scale must be at most 18".into());
        }
        let (negative, unsigned) = if let Some(rest) = field.strip_prefix('-') {
            (true, rest)
        } else {
            (false, field.strip_prefix('+').unwrap_or(field))
        };
        let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
        if whole.is_empty()
            || !whole.bytes().all(|byte| byte.is_ascii_digit())
            || !fraction.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err("expected a decimal number".into());
        }
        let width = SCALE as usize;
        if fraction.len() > width
            && !fraction.as_bytes()[width..]
                .iter()
                .all(|byte| *byte == b'0')
        {
            return Err(format!("decimal loses precision at scale {SCALE}"));
        }
        let mut coefficient = 0_i128;
        for digit in whole
            .bytes()
            .chain(fraction.bytes().take(width))
            .chain(std::iter::repeat_n(
                b'0',
                width.saturating_sub(fraction.len()),
            ))
        {
            coefficient = coefficient
                .checked_mul(10)
                .and_then(|value| value.checked_add(i128::from(digit - b'0')))
                .ok_or("decimal overflow")?;
        }
        if negative {
            coefficient = -coefficient;
        }
        // DECODE ?: decimal text parsing constructs Decimal from its coefficient before downstream use is known.
        Self::from_scaled(i64::try_from(coefficient).map_err(|_| "decimal exceeds i64 range")?)
    }

    #[cfg(feature = "parquet")]
    // DECODE ?: Decimal Arrow loading reconstructs a whole logical column without a recorded read boundary.
    fn load_arrow(column: &dyn arrow_array::Array) -> Result<Vec<Self>, crate::ColumnError> {
        use arrow_schema::DataType;
        if let (Some(array), DataType::Decimal128(_, scale)) = (
            column
                .as_any()
                .downcast_ref::<arrow_array::Decimal128Array>(),
            column.data_type(),
        ) {
            array
                .iter()
                .enumerate()
                .map(|(row, value)| {
                    let value = value.ok_or_else(|| crate::ColumnError::null(row))?;
                    // DECODE ?: each Arrow decimal coefficient is rescaled into a host value for an unknown consumer.
                    Self::rescale(value, *scale).map_err(|message| crate::ColumnError {
                        row,
                        // DECODE P: failed decimal rescaling exposes the source value as diagnostic error text only.
                        value: crate::parquet_source::decimal_text(value, *scale),
                        message,
                    })
                })
                .collect()
        } else {
            // DECODE ?: non-Decimal128 Arrow fallback reconstructs Decimal through generic text parsing.
            crate::parquet_source::parse_arrow(column, Self::load)
        }
    }

    #[cfg(feature = "parquet")]
    fn load_arrow_into(
        column: &dyn arrow_array::Array,
        mut emit: impl FnMut(Self),
    ) -> Result<(), crate::ColumnError> {
        if let (Some(array), arrow_schema::DataType::Decimal128(_, scale)) = (
            column
                .as_any()
                .downcast_ref::<arrow_array::Decimal128Array>(),
            column.data_type(),
        ) {
            for (row, value) in array.iter().enumerate() {
                let value = value.ok_or_else(|| crate::ColumnError::null(row))?;
                emit(
                    Self::rescale(value, *scale).map_err(|message| crate::ColumnError {
                        row,
                        value: crate::parquet_source::decimal_text(value, *scale),
                        message,
                    })?,
                );
            }
            Ok(())
        } else {
            crate::parquet_source::parse_arrow_into(column, Self::load, emit)
        }
    }
}

impl<const SCALE: u32, const PRECISION: u32> FromStr for Decimal<SCALE, PRECISION> {
    type Err = String;
    fn from_str(field: &str) -> Result<Self, Self::Err> {
        // DECODE ?: Decimal FromStr forwards logical parsing for callers whose runtime use is not recorded.
        Self::load(field)
    }
}

impl<const SCALE: u32, const PRECISION: u32> fmt::Display for Decimal<SCALE, PRECISION> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if SCALE > 18 {
            return Err(fmt::Error);
        }
        if self.0 < 0 {
            write!(f, "-")?;
        }
        let magnitude = self.0.unsigned_abs();
        let divisor = 10_u64.pow(SCALE);
        write!(f, "{}", magnitude / divisor)?;
        if SCALE > 0 {
            write!(
                f,
                ".{:0width$}",
                magnitude % divisor,
                width = SCALE as usize
            )?;
        }
        Ok(())
    }
}

/// Gregorian date represented by signed days since 1970-01-01.
/// Its transparent representation is the signed `i32` epoch-day count.
///
/// The type's range is the loader's: years 0000 through 9999, i.e. epoch days
/// [`Date::MIN`]`..=`[`Date::MAX`], exactly the dates `YYYY-MM-DD` parses and
/// `Display` prints. Every constructor establishes it: parsing and
/// [`Date::from_days`] check it, and [`Date::from_encoded_days`] decodes only
/// day counts that a valid `Date` produced.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date(i32);

impl Date {
    /// 0000-01-01.
    pub const MIN: Self = Self(-719_528);
    /// 9999-12-31.
    pub const MAX: Self = Self(2_932_896);

    /// The checked constructor for day counts from outside the type (source
    /// columns, user input): rejects days outside [`Date::MIN`]`..=`[`Date::MAX`].
    // DECODE ?: Date::from_days constructs a logical date from epoch days with no caller-use contract.
    pub fn from_days(days_since_epoch: i32) -> Result<Self, String> {
        if (Self::MIN.0..=Self::MAX.0).contains(&days_since_epoch) {
            Ok(Self(days_since_epoch))
        } else {
            Err("date outside 0000-01-01..=9999-12-31".into())
        }
    }

    /// The decode constructor of the epoch-day encoding.
    ///
    /// Input contract (not checked): `days_since_epoch` is
    /// [`Date::days_since_epoch`] of a valid `Date`, carried unchanged through
    /// an encoding (a device column, a packed field, a manifest written from
    /// loaded dates). The encoder's `Date` established the range, so decoding
    /// needs no check. Day counts from any other source use [`Date::from_days`].
    // DECODE ?: Date::from_encoded_days reconstructs a logical date from its own encoding for mixed callers.
    pub const fn from_encoded_days(days_since_epoch: i32) -> Self {
        Self(days_since_epoch)
    }

    pub const fn days_since_epoch(self) -> i32 {
        self.0
    }
}

/// The range view of a date is its epoch-day count.
impl crate::IntegerView for Date {
    #[inline]
    fn integer(&self) -> i128 {
        i128::from(self.0)
    }
}

/// IX-OrderKey: the derived order is the epoch-day count's.
impl cq_storage::OrderKey for Date {
    type Ordinal = u64;

    #[inline]
    fn ordinal(&self) -> u64 {
        cq_storage::OrderKey::ordinal(&self.0)
    }
}

impl cq_storage::scan::OrdinalDecode for Date {
    const WIDTH: cq_storage::scan::Width = cq_storage::scan::Width::W32;
    fn from_ordinal(ordinal: u64) -> Self {
        Self(<i32 as cq_storage::scan::OrdinalDecode>::from_ordinal(
            ordinal,
        ))
    }
}

impl Load for Date {
    const KEY_ENCODING: Option<crate::set_manifest::KeyEncoding> =
        Some(crate::set_manifest::KeyEncoding::Date);
    // DECODE ?: Date::load reconstructs a logical Gregorian date for generic Load consumers.
    fn load(field: &str) -> Result<Self, String> {
        let bytes = field.as_bytes();
        if bytes.len() != 10
            || bytes[4] != b'-'
            || bytes[7] != b'-'
            || !bytes
                .iter()
                .enumerate()
                .all(|(i, byte)| i == 4 || i == 7 || byte.is_ascii_digit())
        {
            return Err("expected ISO date YYYY-MM-DD".into());
        }
        let year: i32 = field[..4].parse().map_err(|_| "invalid year")?;
        let month: i32 = field[5..7].parse().map_err(|_| "invalid month")?;
        let day: i32 = field[8..].parse().map_err(|_| "invalid day")?;
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let max_day = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => return Err("date month outside 1..12".into()),
        };
        if !(1..=max_day).contains(&day) {
            return Err("date day outside month's range".into());
        }
        // March-based Gregorian eras make leap-day handling uniform.
        let adjusted_year = year - i32::from(month <= 2);
        let era = adjusted_year.div_euclid(400);
        let year_of_era = adjusted_year - era * 400;
        let march_month = month + if month > 2 { -3 } else { 9 };
        let day_of_year = (153 * march_month + 2) / 5 + day - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        // DECODE ?: parsed Gregorian components become Date before its downstream purpose is known.
        Ok(Self(era * 146097 + day_of_era - 719468))
    }

    #[cfg(feature = "parquet")]
    // DECODE ?: Date Arrow loading reconstructs dates for arbitrary batch consumers.
    fn load_arrow(column: &dyn arrow_array::Array) -> Result<Vec<Self>, crate::ColumnError> {
        if let Some(array) = column.as_any().downcast_ref::<arrow_array::Date32Array>() {
            array
                .iter()
                .enumerate()
                .map(|(row, value)| date32(row, value))
                .collect()
        } else {
            // DECODE ?: Date Arrow fallback reconstructs logical dates via the generic parser.
            crate::parquet_source::parse_arrow(column, Self::load)
        }
    }

    #[cfg(feature = "parquet")]
    fn load_arrow_into(
        column: &dyn arrow_array::Array,
        mut emit: impl FnMut(Self),
    ) -> Result<(), crate::ColumnError> {
        if let Some(array) = column.as_any().downcast_ref::<arrow_array::Date32Array>() {
            for (row, value) in array.iter().enumerate() {
                emit(date32(row, value)?);
            }
            Ok(())
        } else {
            crate::parquet_source::parse_arrow_into(column, Self::load, emit)
        }
    }
}

/// An Arrow `Date32` cell is source input: its day count is checked against
/// the type's range, as text is by parsing.
#[cfg(feature = "parquet")]
// DECODE ?: Date32 epoch-day values become Date wrappers without opaque-read or publication facts.
pub(crate) fn date32(row: usize, value: Option<i32>) -> Result<Date, crate::ColumnError> {
    let days = value.ok_or_else(|| crate::ColumnError::null(row))?;
    Date::from_days(days).map_err(|message| crate::ColumnError {
        row,
        value: days.to_string(),
        message,
    })
}

impl FromStr for Date {
    type Err = String;
    fn from_str(field: &str) -> Result<Self, Self::Err> {
        // DECODE ?: Date FromStr delegates reconstruction with no evidence about subsequent operations.
        Self::load(field)
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shifted = i64::from(self.0) + 719468;
        let era = shifted.div_euclid(146097);
        let day_of_era = shifted - era * 146097;
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146096) / 365;
        let mut year = year_of_era + era * 400;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let march_month = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * march_month + 2) / 5 + 1;
        let month = march_month + if march_month < 10 { 3 } else { -9 };
        year += i64::from(month <= 2);
        write!(f, "{year:04}-{month:02}-{day:02}")
    }
}
