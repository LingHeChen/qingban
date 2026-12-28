use super::*;

pub(super) fn power(x: f64, y: f64) -> Eval {
    if x == 0. && y < 0. {
        return Err(Divide);
    }
    if x == 0. && y == 0. {
        return Err(Num);
    }
    let value = x.powf(y);
    if !value.is_finite() {
        return Err(Num);
    }
    Ok(Scalar::Number(value))
}

pub(super) fn round(name: &str, value: f64, decimals: f64) -> Eval {
    let places = decimals.trunc() as i32;
    if places > 308 || value == 0. {
        return Scalar::num(value);
    }
    if places < -308 {
        return if name == "ROUNDUP" {
            Err(Num)
        } else {
            Scalar::num(0.)
        };
    }
    let scale = 10f64.powi(places.abs());
    let mut scaled = if places < 0 {
        value.abs() / scale
    } else {
        value.abs() * scale
    };
    if !scaled.is_finite() || scaled >= 1e16 {
        return Scalar::num(value);
    }
    // Avoid losing a cent when decimal values land a machine unit below
    // their intended boundary (e.g. 1.005 or 0.29).
    let step = if name == "ROUND" { 0.5 } else { 1. };
    let nearest = (scaled / step).round() * step;
    if (nearest - scaled).abs() <= scaled * f64::EPSILON * 2. {
        scaled = nearest;
    }
    let integer = match name {
        "ROUND" => scaled.round(),
        "ROUNDUP" => scaled.ceil(),
        _ => scaled.floor(),
    };
    let result = if places < 0 {
        integer * scale
    } else {
        integer / scale
    };
    if !result.is_finite() {
        return Err(Num);
    }
    Scalar::num(if result == 0. {
        0.
    } else {
        result.copysign(value)
    })
}

// Keep CEILING/FLOOR's original signed significance semantics. For a
// negative number a negative step reverses the direction of rounding.
fn multiple(name: &str, n: f64, step: f64) -> Eval {
    if step == 0. {
        return if name == "FLOOR" {
            Err(Divide)
        } else {
            Scalar::num(0.)
        };
    }
    if n == 0. {
        return Scalar::num(0.);
    }
    if (n > 0. && step < 0.) || (name == "MROUND" && n < 0. && step > 0.) {
        return Err(Num);
    }
    let mut units = n / step;
    if !units.is_finite() || units.abs() >= (1_u64 << 53) as f64 {
        // At this magnitude adjacent representable numbers are already at
        // least one step apart.
        return Scalar::num(n);
    }
    let scale = if name == "MROUND" { 2. } else { 1. };
    let nearest = (units * scale).round() / scale;
    if (nearest - units).abs() <= units.abs() * f64::EPSILON * 2. {
        units = nearest;
    }
    let whole = match name {
        "CEILING" => units.ceil(),
        "FLOOR" => units.floor(),
        _ => units.round(),
    };
    // For decimal steps do the multiplication in integral units first.
    // 7 × 0.2 should compare equal to a cell containing the literal 1.4.
    let mut value = if whole == units { n } else { whole * step };
    if step.fract() != 0. && whole != units {
        let mut factor = 1.;
        for _ in 1..=15 {
            factor *= 10.;
            let scaled = step * factor;
            let integral = scaled.round();
            if (scaled - integral).abs() <= scaled.abs() * f64::EPSILON * 2. {
                if (whole * integral).abs() < (1_u64 << 53) as f64 {
                    value = whole * integral / factor;
                }
                break;
            }
        }
    }
    if !value.is_finite() {
        return Err(Num);
    }
    Scalar::num(if value == 0. { 0. } else { value })
}

impl Calc<'_> {
    pub(super) fn number_function(&mut self, i: usize, name: &str, args: &[Expr]) -> Eval {
        match (name, args) {
            ("INT", [arg]) => Scalar::num(self.eval(i, arg)?.numeric()?.floor()),
            ("TRUNC", [arg]) => Scalar::num(self.eval(i, arg)?.numeric()?.trunc()),
            ("CEILING" | "FLOOR" | "MROUND", [arg, significance]) => multiple(
                name,
                self.eval(i, arg)?.numeric()?,
                self.eval(i, significance)?.numeric()?,
            ),
            ("ODD" | "EVEN", [arg]) => {
                let n = self.eval(i, arg)?.numeric()?;
                let magnitude = n.abs().ceil();
                let odd = name == "ODD";
                if odd && magnitude >= (1_u64 << 53) as f64 {
                    return Err(Num);
                }
                let rounded = magnitude + f64::from((magnitude % 2. == 1.) != odd);
                Scalar::num(if n < 0. { -rounded } else { rounded })
            }
            ("SQRT", [arg]) => {
                let n = self.eval(i, arg)?.numeric()?;
                if n < 0. {
                    return Err(Num);
                }
                Scalar::num(n.sqrt())
            }
            ("ROUND" | "ROUNDUP" | "ROUNDDOWN" | "TRUNC", [arg, places]) => {
                let n = self.eval(i, arg)?.numeric()?;
                round(name, n, self.eval(i, places)?.numeric()?)
            }
            ("MOD", [arg, divisor]) => {
                let x = self.eval(i, arg)?.numeric()?;
                let y = self.eval(i, divisor)?.numeric()?;
                if y == 0. {
                    return Err(Divide);
                }
                let r = x % y;
                Scalar::num(if r == 0. {
                    0.
                } else if r.is_sign_positive() != y.is_sign_positive() {
                    r + y
                } else {
                    r
                })
            }
            ("POWER", [arg, exp]) => {
                power(self.eval(i, arg)?.numeric()?, self.eval(i, exp)?.numeric()?)
            }
            ("LARGE" | "SMALL", [_, rank]) => {
                let k = self.eval(i, rank)?.numeric()?.ceil();
                if k < 1. {
                    return Err(Num);
                }
                self.order_statistic(i, &args[..1], Some((k as usize, name == "LARGE")))
            }
            ("MEDIAN", [_, ..]) => self.order_statistic(i, args, None),
            _ => Err(Unsupported),
        }
    }

    fn order_statistic(&mut self, i: usize, args: &[Expr], rank: Option<(usize, bool)>) -> Eval {
        if let [Expr::Reference(r)] = args {
            return self.order_range(self.area(i, r)?, rank);
        }
        let mut values = Vec::new();
        for arg in args {
            if let Expr::Reference(r) = arg {
                let a = self.area(i, r)?;
                for n in 0..a.len() {
                    if let Scalar::Number(x) = self.read(a.sheet, a.pos(n))? {
                        if values.len() >= super::super::sheet::ROWS {
                            return Err(Limit);
                        }
                        values.push(x);
                    }
                }
            } else {
                values.push(self.eval(i, arg)?.numeric()?);
            }
        }
        let size = values.len();
        let at = if let Some((k, large)) = rank {
            if k > size {
                return Err(Num);
            }
            if large { size - k } else { k - 1 }
        } else {
            if size == 0 {
                return Scalar::num(0.);
            }
            size / 2
        };
        let (smaller, value, _) = values.select_nth_unstable_by(at, f64::total_cmp);
        if rank.is_none() && size.is_multiple_of(2) {
            let prev = smaller.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            Scalar::num(prev * 0.5 + *value * 0.5)
        } else {
            Scalar::num(*value)
        }
    }
}
