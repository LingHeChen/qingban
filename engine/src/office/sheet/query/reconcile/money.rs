//! Checked, variable-scale decimal arithmetic. There is no rounding or
//! numeric fallback for malformed or out-of-range accounting inputs.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Money {
    units: i128,
    scale: u32,
}

impl Money {
    pub(super) fn parse(input: &str) -> Option<Self> {
        let raw = input.trim();
        let (negative, raw) = if let Some(negative) = raw.strip_prefix('(') {
            (true, negative.strip_suffix(')')?)
        } else {
            (
                raw.starts_with('-'),
                raw.strip_prefix(['+', '-']).unwrap_or(raw),
            )
        };
        let raw = raw.strip_prefix(['¥', '￥']).unwrap_or(raw);
        let (base, exponent) = match raw.split_once(['e', 'E']) {
            Some((base, exp)) => (base, exp.parse::<i32>().ok()?),
            None => (raw, 0),
        };
        let mut units = 0i128;
        let mut digits = 0;
        let mut fraction = 0i32;
        let mut decimal = false;
        let mut group = None;
        for b in base.bytes() {
            match b {
                b'.' if !decimal => {
                    if group.is_some_and(|n| n != 3) {
                        return None;
                    }
                    decimal = true;
                }
                b',' if !decimal && group.map_or((1..=3).contains(&digits), |n| n == 3) => {
                    group = Some(0);
                }
                b'0'..=b'9' => {
                    units = units.checked_mul(10)?.checked_add(i128::from(b - b'0'))?;
                    digits += 1;
                    if decimal {
                        fraction += 1;
                    } else if let Some(n) = &mut group {
                        *n += 1;
                    }
                }
                _ => return None,
            }
        }
        if digits == 0 || group.is_some_and(|n| n != 3) {
            return None;
        }
        if units == 0 {
            return Some(Self { units, scale: 0 });
        }
        let mut scale = fraction.checked_sub(exponent)?;
        while scale > 0 && units % 10 == 0 {
            units /= 10;
            scale -= 1;
        }
        if scale < 0 {
            units = units.checked_mul(10i128.checked_pow(scale.unsigned_abs())?)?;
            scale = 0;
        }
        (scale <= 38).then_some(Self {
            units: if negative { -units } else { units },
            scale: scale as u32,
        })
    }

    fn aligned(self, other: Self) -> Option<(i128, i128, u32)> {
        let scale = self.scale.max(other.scale);
        let scaled = |x: Self| x.units.checked_mul(10i128.checked_pow(scale - x.scale)?);
        Some((scaled(self)?, scaled(other)?, scale))
    }

    pub(super) fn minus(self, other: Self) -> Option<Self> {
        let (left, right, scale) = self.aligned(other)?;
        Some(Self {
            units: left.checked_sub(right)?,
            scale,
        })
    }

    pub(super) fn plus(self, other: Self) -> Option<Self> {
        if other.zero() {
            return Some(self);
        }
        let (left, right, mut scale) = self.aligned(other)?;
        let mut units = left.checked_add(right)?;
        while scale > 0 && units % 10 == 0 {
            units /= 10;
            scale -= 1;
        }
        Some(Self { units, scale })
    }

    pub(super) fn zero(self) -> bool {
        self.units == 0
    }

    pub(super) fn tolerance(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return Some(Self::default());
        }
        Self::parse(text).filter(|n| n.units >= 0)
    }

    pub(super) fn within(self, tolerance: Self) -> bool {
        // Only one side grows. A saturated u128 always exceeds the other
        // side's unscaled i128 magnitude, including at 38 decimal places.
        let scale = self.scale.max(tolerance.scale);
        let units = |v: Self| {
            v.units
                .unsigned_abs()
                .saturating_mul(10u128.pow(scale - v.scale))
        };
        units(self) <= units(tolerance)
    }

    // Larger numbers stay inline text; Excel numeric cells lose digits.
    pub(super) fn safe_number(self) -> bool {
        self.units.unsigned_abs() < 1_000_000_000_000_000
    }
}

impl std::fmt::Display for Money {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.scale == 0 || self.units == 0 {
            return write!(f, "{}", self.units);
        }
        let n = self.units.unsigned_abs();
        let divisor = 10u128.pow(self.scale);
        let sign = if self.units < 0 { "-" } else { "" };
        write!(
            f,
            "{sign}{}.{:0width$}",
            n / divisor,
            n % divisor,
            width = self.scale as usize
        )
    }
}
