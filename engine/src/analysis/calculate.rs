use super::{
    column::{Column, Data, Kind, Value},
    table::Table,
};
use anyhow::{Context, Result, ensure};
use rayon::prelude::*;

fn number(x: Value<'_>, kind: Kind) -> f64 {
    match (x, kind) {
        (Value::Int(n), Kind::Int(scale)) => n as f64 / 10f64.powi(scale as i32),
        (Value::Float(n), _) => n,
        _ => unreachable!(),
    }
}

impl Table {
    pub fn calculate(&self, name: &str, left: &str, op: &str, right: &str) -> Result<Self> {
        ensure!(
            !name.trim().is_empty() && self.column(name).is_err(),
            "新列名为空或已存在「{name}」"
        );
        ensure!(matches!(op, "+" | "-" | "*" | "/"), "计算支持 + - * /");
        let a = self.data(left)?;
        let b = self.data(right)?;
        let (l, r) = (a.kind(), b.kind());
        ensure!(l != Kind::Text && r != Kind::Text, "计算列要求两个数值列");
        let kind = match (l, r, op) {
            (_, _, "/") => Kind::Float,
            (Kind::Int(s), Kind::Int(t), _) => {
                let scale = if op == "*" { s + t } else { s.max(t) };
                ensure!(scale <= 18, "计算结果精度超过 18 位小数");
                Kind::Int(scale)
            }
            _ => Kind::Float,
        };
        // Write directly into the final column. A filtered view only needs a
        // byte per physical row to skip excluded values, including overflows.
        let selected = (self.len() != self.physical).then(|| {
            let mut bits = vec![false; self.physical];
            for pos in 0..self.len() {
                bits[self.id(pos) as usize] = true;
            }
            bits
        });
        let compute = |row: usize| -> Result<Value<'static>> {
            if selected.as_ref().is_some_and(|bits| !bits[row]) {
                return Ok(Value::Null);
            }
            let (x, y) = (a.at(row), b.at(row));
            if x.is_null() || y.is_null() {
                return Ok(Value::Null);
            }
            if let (Kind::Int(scale), Kind::Int(s), Kind::Int(t), Value::Int(x), Value::Int(y)) =
                (kind, l, r, x, y)
            {
                let x = i128::from(x);
                let y = i128::from(y);
                let result = if op == "*" {
                    x * y
                } else {
                    let left = x * 10i128.pow((scale - s) as u32);
                    let right = y * 10i128.pow((scale - t) as u32);
                    if op == "+" {
                        left + right
                    } else {
                        left - right
                    }
                };
                let n = i64::try_from(result)
                    .with_context(|| format!("列「{name}」第 {} 条记录计算溢出", row + 1))?;
                return Ok(Value::Int(n));
            }
            let (x, y) = (number(x, l), number(y, r));
            if op == "/" && y == 0. {
                return Ok(Value::Null);
            }
            let n = match op {
                "+" => x + y,
                "-" => x - y,
                "*" => x * y,
                _ => x / y,
            };
            ensure!(n.is_finite(), "列「{name}」第 {} 条记录计算溢出", row + 1);
            Ok(Value::Float(n))
        };
        let data = match kind {
            Kind::Int(scale) => {
                let mut values = vec![0; self.physical];
                let mut valid = vec![false; self.physical];
                values
                    .par_iter_mut()
                    .zip(valid.par_iter_mut())
                    .enumerate()
                    .with_min_len(8192)
                    .try_for_each(|(i, (v, ok))| -> Result<()> {
                        if let Value::Int(x) = compute(i)? {
                            *v = x;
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
                let mut values = vec![f64::NAN; self.physical];
                values
                    .par_iter_mut()
                    .enumerate()
                    .with_min_len(8192)
                    .try_for_each(|(i, v)| -> Result<()> {
                        if let Value::Float(x) = compute(i)? {
                            *v = x;
                        }
                        Ok(())
                    })?;
                Data::Floats(values)
            }
            Kind::Text => unreachable!(),
        };
        let mut out = self.clone();
        out.columns.push(Column::new(name.into(), data));
        Ok(out)
    }
}
