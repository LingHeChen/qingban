//! Column storage for the analytic snapshot. No per-cell allocations in text
//! columns, no f64 round-trip for identifiers or fixed-point amounts.
use anyhow::{Context, Result, bail, ensure};
use rayon::prelude::*;
use std::{
    cmp::Ordering,
    hash::{Hash, Hasher},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Text,
    Int(u8), // scale, with zero for whole numbers
    Float,
}
impl Kind {
    pub fn label(self) -> String {
        match self {
            Self::Text => "text".into(),
            Self::Int(0) => "int".into(),
            Self::Int(scale) => format!("decimal:{scale}"),
            Self::Float => "float".into(),
        }
    }
    pub fn parse(name: &str) -> Result<Self> {
        Ok(match name {
            "text" => Self::Text,
            "int" => Self::Int(0),
            "float" => Self::Float,
            _ => {
                let scale = name
                    .strip_prefix("decimal:")
                    .and_then(|v| v.parse::<u8>().ok())
                    .filter(|s| (1..=18).contains(s))
                    .context("类型应为 text、int、float 或 decimal:1 至 decimal:18")?;
                Self::Int(scale)
            }
        })
    }
    pub fn parse_value(self, s: &str) -> Result<Value<'_>> {
        if s.is_empty() {
            return Ok(Value::Null);
        }
        Ok(match self {
            Self::Text => Value::Text(s),
            Self::Int(scale) => {
                Value::Int(fixed(s.trim(), scale).with_context(|| {
                    format!("无法精确转换为 {}，请检查精度和范围", self.label())
                })?)
            }
            Self::Float => Value::Float(
                s.trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|f| f.is_finite())
                    .context("需要有限数值")?,
            ),
        })
    }
}

/// Parses decimal literals and scientific notation with no implicit rounding.
fn fixed(s: &str, scale: u8) -> Option<i64> {
    if scale == 0
        && let Ok(v) = s.parse()
    {
        return Some(v);
    }
    let negative = s.starts_with('-');
    let s = s.strip_prefix(['-', '+']).unwrap_or(s);
    let (base, exponent) = if let Some((base, e)) = s.split_once(['e', 'E']) {
        (base, e.parse::<i32>().ok()?)
    } else {
        (s, 0)
    };
    let mut total = 0i128;
    let mut digits = 0;
    let mut fractional = 0;
    let mut dot = false;
    for c in base.bytes() {
        if c == b'.' && !dot {
            dot = true;
            continue;
        }
        if !c.is_ascii_digit() {
            return None;
        }
        digits += 1;
        if dot {
            fractional += 1;
        }
        total = total.checked_mul(10)?.checked_add(i128::from(c - b'0'))?;
    }
    if digits == 0 {
        return None;
    }
    if total == 0 {
        return Some(0);
    }
    let power = i32::from(scale)
        .checked_add(exponent)?
        .checked_sub(fractional)?;
    let factor = 10i128.checked_pow(power.unsigned_abs())?;
    if power < 0 {
        if total % factor != 0 {
            return None;
        }
        total /= factor;
    } else {
        total = total.checked_mul(factor)?;
    }
    i64::try_from(if negative { -total } else { total }).ok()
}
fn decimal_string(n: i64, scale: u8) -> String {
    if scale == 0 {
        return n.to_string();
    }
    let sign = if n < 0 { "-" } else { "" };
    let m = n.unsigned_abs();
    let d = 10u64.pow(u32::from(scale));
    format!("{sign}{}.{:0width$}", m / d, m % d, width = scale as usize)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value<'a> {
    Null,
    Int(i64),
    Float(f64),
    Text(&'a str),
}
impl Value<'_> {
    pub fn is_null(self) -> bool {
        matches!(self, Self::Null)
    }
    pub fn cmp(self, other: Self) -> Ordering {
        match (self, other) {
            (Self::Null, Self::Null) => Ordering::Equal,
            (Self::Null, _) => Ordering::Greater,
            (_, Self::Null) => Ordering::Less,
            (Self::Text(a), Self::Text(b)) => a.cmp(b),
            (Self::Int(a), Self::Int(b)) => a.cmp(&b),
            (Self::Float(a), Self::Float(b)) => a.partial_cmp(&b).unwrap(),
            _ => unreachable!("one comparison must have one declared type"),
        }
    }
    pub fn hash_to(self, h: &mut impl Hasher) {
        match self {
            Self::Null => 0u8.hash(h),
            Self::Text(s) => s.hash(h),
            Self::Int(n) => n.hash(h),
            Self::Float(n) => (if n == 0. { 0 } else { n.to_bits() }).hash(h),
        }
    }
    pub fn format(self, kind: Kind) -> String {
        match self {
            Self::Null => String::new(),
            Self::Text(s) => s.into(),
            Self::Int(v) => match kind {
                Kind::Int(scale) => decimal_string(v, scale),
                _ => unreachable!(),
            },
            Self::Float(v) => v.to_string(),
        }
    }
    pub fn json(self, kind: Kind) -> serde_json::Value {
        match self {
            Self::Null => serde_json::Value::Null,
            Self::Float(n) => n.into(),
            Self::Int(n) if kind == Kind::Int(0) && n.unsigned_abs() < 1 << 53 => n.into(),
            _ => self.format(kind).into(),
        }
    }
}

#[derive(Default, Debug)]
pub struct Text {
    pub(crate) bytes: String,
    pub(crate) ends: Vec<u32>,
}
impl Text {
    pub fn len(&self) -> usize {
        self.ends.len()
    }
    pub fn reserve_nulls(&mut self, len: usize) {
        self.ends.resize(len, self.bytes.len() as u32);
    }
    pub fn push(&mut self, value: &str) -> Result<()> {
        ensure!(
            self.bytes.len() + value.len() <= u32::MAX as usize,
            "单列文本超过 4 GiB"
        );
        self.bytes.push_str(value);
        self.ends.push(self.bytes.len() as u32);
        Ok(())
    }
    fn at(&self, i: usize) -> &str {
        let start = if i == 0 { 0 } else { self.ends[i - 1] as usize };
        &self.bytes[start..self.ends[i] as usize]
    }
    pub fn value(&self, i: usize) -> Value<'_> {
        match self.at(i) {
            "" => Value::Null,
            s => Value::Text(s),
        }
    }
    // Once a non-empty prefix already contains text, no later values
    // can make the whole column numeric.
    pub fn definitely_text(&self) -> bool {
        !self.bytes.is_empty() && self.infer() == Kind::Text
    }
    fn infer(&self) -> Kind {
        // Infer conservatively from the entire column. A late text value or a
        // padded identifier must not get truncated by a sample-based guess.
        let mut int = true;
        let mut any = false;
        for i in 0..self.len() {
            let s = self.at(i);
            if s.is_empty() {
                continue;
            }
            any = true;
            let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
            if (digits.starts_with('0') && digits.as_bytes().get(1).is_some_and(u8::is_ascii_digit))
                || digits.bytes().filter(u8::is_ascii_digit).count() > 15
            {
                return Kind::Text;
            }
            if s.parse::<i64>().is_ok() {
                continue;
            }
            if !s.parse::<f64>().is_ok_and(f64::is_finite) {
                return Kind::Text;
            }
            int = false;
        }
        if !any {
            Kind::Text
        } else if int {
            Kind::Int(0)
        } else {
            Kind::Float
        }
    }
    pub fn into_column(
        self,
        name: String,
        requested: Option<Kind>,
        first_row: usize,
    ) -> Result<Column> {
        let kind = requested.unwrap_or_else(|| self.infer());
        if kind == Kind::Text {
            return Ok(Column::new(name, Data::Text(self)));
        }
        let error = |i| format!("列「{name}」第 {} 行", first_row + i);
        let data = match kind {
            Kind::Int(scale) => {
                let mut values = vec![0; self.len()];
                let mut valid = vec![false; self.len()];
                values
                    .par_iter_mut()
                    .zip(valid.par_iter_mut())
                    .enumerate()
                    .with_min_len(8192)
                    .try_for_each(|(i, (v, ok))| -> Result<()> {
                        if let Value::Int(n) =
                            kind.parse_value(self.at(i)).with_context(|| error(i))?
                        {
                            *v = n;
                            *ok = true;
                        }
                        Ok(())
                    })?;
                Data::Ints {
                    values,
                    valid,
                    scale,
                }
            }
            Kind::Float => {
                let mut values = vec![f64::NAN; self.len()];
                values
                    .par_iter_mut()
                    .enumerate()
                    .with_min_len(8192)
                    .try_for_each(|(i, v)| -> Result<()> {
                        if let Value::Float(n) =
                            kind.parse_value(self.at(i)).with_context(|| error(i))?
                        {
                            *v = n;
                        }
                        Ok(())
                    })?;
                Data::Floats(values)
            }
            Kind::Text => unreachable!(),
        };
        Ok(Column::new(name, data))
    }
}

// A small dictionary is built as soon as a column is known to contain text.
// If many new labels arrive late, expand the prefix without losing any rows.
pub const DICT_SAMPLE: usize = 8192;
pub struct Dictionary {
    index: ahash::AHashMap<String, u8>,
    labels: Text,
    codes: Vec<u8>,
}
impl Dictionary {
    pub fn from_text(t: &Text) -> Option<Self> {
        if t.len() < DICT_SAMPLE {
            return None;
        }
        let mut out = Self {
            index: ahash::AHashMap::new(),
            labels: Text::default(),
            codes: Vec::with_capacity(t.len()),
        };
        for i in 0..t.len() {
            if !out.append(t.at(i)) {
                return None;
            }
        }
        Some(out)
    }
    pub fn len(&self) -> usize {
        self.codes.len()
    }
    pub fn append(&mut self, text: &str) -> bool {
        if let Some(&code) = self.index.get(text) {
            self.codes.push(code);
            return true;
        }
        let Ok(code) = u8::try_from(self.labels.len()) else {
            return false;
        };
        if self.labels.bytes.len() + text.len() > 1024 * 1024 || self.labels.push(text).is_err() {
            return false;
        }
        self.index.insert(text.to_owned(), code);
        self.codes.push(code);
        true
    }
    pub fn expand(&self) -> Result<Text> {
        let mut raw = Text::default();
        raw.ends.reserve(self.len());
        for &code in &self.codes {
            raw.push(self.labels.at(code as usize))?;
        }
        Ok(raw)
    }
    pub fn finish(self) -> Data {
        Data::Dictionary {
            labels: self.labels,
            codes: self.codes,
        }
    }
}

#[derive(Debug)]
pub enum Data {
    Text(Text),
    Dictionary {
        labels: Text,
        codes: Vec<u8>,
    },
    Ints {
        values: Vec<i64>,
        valid: Vec<bool>,
        scale: u8,
    },
    Floats(Vec<f64>), // only finite inputs, so NaN is a lossless null marker
}
impl Data {
    /// Capacity, including unused slots, for the desktop's retention limit.
    #[cfg(feature = "mcp")]
    pub(super) fn allocated_bytes(&self) -> usize {
        let text = |t: &Text| t.bytes.capacity() + t.ends.capacity() * size_of::<u32>();
        match self {
            Self::Ints { values, valid, .. } => {
                values.capacity() * size_of::<i64>() + valid.capacity()
            }
            Self::Floats(v) => v.capacity() * size_of::<f64>(),
            Self::Text(t) => text(t),
            Self::Dictionary { labels, codes } => text(labels) + codes.capacity(),
        }
    }
    /// Logical payload, excluding allocation slack and temporary work arrays.
    pub fn bytes(&self) -> usize {
        match self {
            Self::Ints { values, valid, .. } => values.len() * 8 + valid.len(),
            Self::Floats(v) => v.len() * 8,
            Self::Text(t) => t.bytes.len() + t.ends.len() * 4,
            Self::Dictionary { labels, codes } => {
                labels.bytes.len() + labels.ends.len() * 4 + codes.len()
            }
        }
    }
    pub fn empty(kind: Kind, len: usize) -> Self {
        match kind {
            Kind::Text => Self::Text(Text {
                bytes: String::new(),
                ends: Vec::with_capacity(len),
            }),
            Kind::Float => Self::Floats(Vec::with_capacity(len)),
            Kind::Int(scale) => Self::Ints {
                values: Vec::with_capacity(len),
                valid: Vec::with_capacity(len),
                scale,
            },
        }
    }
    pub fn push(&mut self, v: Value<'_>) -> Result<()> {
        match (self, v) {
            (Self::Ints { values, valid, .. }, Value::Int(n)) => {
                values.push(n);
                valid.push(true);
            }
            (Self::Ints { values, valid, .. }, Value::Null) => {
                values.push(0);
                valid.push(false);
            }
            (Self::Floats(values), Value::Float(n)) if n.is_finite() => values.push(n),
            (Self::Floats(values), Value::Null) => values.push(f64::NAN),
            (Self::Text(t), Value::Text(s)) => t.push(s)?,
            (Self::Text(t), Value::Null) => t.push("")?,
            _ => bail!("数值溢出或列类型不一致"),
        }
        Ok(())
    }
    pub fn kind(&self) -> Kind {
        match self {
            Self::Text(_) | Self::Dictionary { .. } => Kind::Text,
            Self::Ints { scale, .. } => Kind::Int(*scale),
            Self::Floats(_) => Kind::Float,
        }
    }
    pub fn len(&self) -> usize {
        match self {
            Self::Text(t) => t.len(),
            Self::Dictionary { codes, .. } => codes.len(),
            Self::Ints { values, .. } => values.len(),
            Self::Floats(v) => v.len(),
        }
    }
    #[inline]
    pub fn at(&self, i: usize) -> Value<'_> {
        match self {
            Self::Text(t) => t.value(i),
            Self::Dictionary { labels, codes } => labels.value(codes[i] as usize),
            Self::Ints { values, valid, .. } => {
                if valid[i] {
                    Value::Int(values[i])
                } else {
                    Value::Null
                }
            }
            Self::Floats(f) => {
                if f[i].is_nan() {
                    Value::Null
                } else {
                    Value::Float(f[i])
                }
            }
        }
    }
}
#[derive(Clone, Debug)]
pub struct Column {
    pub name: String,
    pub data: Arc<Data>,
}
impl Column {
    pub fn new(name: String, data: Data) -> Self {
        let data = match data {
            Data::Text(text) => Dictionary::from_text(&text)
                .map(Dictionary::finish)
                .unwrap_or(Data::Text(text)),
            other => other,
        };
        Self {
            name,
            data: Arc::new(data),
        }
    }
    pub fn gather(&self, ids: impl ExactSizeIterator<Item = Option<u32>>) -> Result<Self> {
        let mut dst = Data::empty(self.data.kind(), ids.len());
        for id in ids {
            dst.push(id.map_or(Value::Null, |i| self.data.at(i as usize)))?;
        }
        Ok(Self::new(self.name.clone(), dst))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_point_is_exact() {
        for (s, d, n) in [
            ("-12.345000", 3, -12345),
            ("3.2e-2", 3, 32),
            ("9.22E+2", 0, 922),
            ("-.25", 2, -25),
            ("-92233720368547758.08", 2, i64::MIN),
        ] {
            assert_eq!(fixed(s, d), Some(n));
            assert_eq!(fixed(&decimal_string(n, d), d), Some(n));
        }
        for s in [
            "11.001",
            "NaN",
            "1e400",
            "1e-900",
            "-",
            ".",
            "4.5.6",
            "12x",
            "1,2",
            "92233720368547758.08",
        ] {
            assert_eq!(fixed(s, 2), None);
        }
    }
}
