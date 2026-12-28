//! All lookups share the ordinary read path. Missing keys are distinct from
//! formula errors, so a fallback cannot mask an out-of-scope reference.
use super::*;

impl Calc<'_> {
    pub(super) fn lookup(&mut self, sheet: usize, name: &str, args: &[Expr]) -> Eval {
        let modern = matches!(name, "XLOOKUP" | "XMATCH");
        let position = name == "XMATCH";
        let arity = if position {
            2..=4
        } else if modern {
            3..=6
        } else {
            3..=4
        };
        if !arity.contains(&args.len()) {
            return Err(Unsupported);
        }
        let needle = self.eval(sheet, &args[0])?;
        let mut keys = self.reference(sheet, &args[1])?;
        let mut fallback = None;
        let (mode, search, output) = if modern {
            if keys.shape().0 != 1 && keys.cols != 1 {
                return Err(Value);
            }
            let output = if position {
                keys
            } else {
                fallback = args
                    .get(3)
                    .filter(|e| !matches!(e, Expr::Constant(Scalar::Blank)));
                let values = self.reference(sheet, &args[2])?;
                if keys.shape() != values.shape() {
                    return Err(Value);
                }
                values
            };
            let mut option = |n: usize, default: f64| match args.get(n) {
                Some(Expr::Constant(Scalar::Blank)) | None => Ok(default),
                Some(x) => self.eval(sheet, x)?.numeric(),
            };
            let start = if position { 2 } else { 4 };
            let mode = option(start, 0.)?;
            let search = option(start + 1, 1.)?;
            if !matches!(mode, -1. | 0. | 1. | 2.) || !matches!(search, -2. | -1. | 1. | 2.) {
                return Err(Value);
            }
            (mode as i8, search as i8, output)
        } else {
            let index = self.eval(sheet, &args[2])?.numeric()?.trunc();
            if index < 1. {
                return Err(Value);
            }
            let vertical = name == "VLOOKUP";
            let available = if vertical { keys.cols } else { keys.shape().0 };
            if index > available as f64 {
                return Err(Ref);
            }
            let approx = args.len() == 3 || self.eval(sheet, &args[3])?.numeric()? != 0.;
            let offset = index as usize - 1;
            let values = if vertical {
                keys.cols = 1;
                Area {
                    left: keys.left + offset,
                    ..keys
                }
            } else {
                keys.rows = 1;
                Area {
                    top: keys.top + offset,
                    ..keys
                }
            };
            (if approx { -1 } else { 2 }, 1, values)
        };
        let found = if search.abs() == 2 {
            if mode == 2 {
                return Err(Unsupported);
            }
            self.binary(keys, &needle, mode, search < 0)?
        } else {
            self.linear(keys, &needle, mode, search < 0, !modern)?
        };
        if let Some(index) = found {
            if position {
                Scalar::num((index + 1) as f64)
            } else {
                self.read(output.sheet, output.pos(index))
            }
        } else if let Some(alt) = fallback {
            self.eval(sheet, alt)
        } else {
            Err(Empty)
        }
    }

    fn linear(
        &mut self,
        keys: Area,
        needle: &Scalar,
        mode: i8,
        reverse: bool,
        legacy: bool,
    ) -> Result<Option<usize>, CalcError> {
        let pattern = match needle {
            Scalar::Text(s) if mode == 2 && s.contains(['*', '?', '~']) => {
                Some(s.to_lowercase().chars().collect::<Vec<_>>())
            }
            _ => None,
        };
        let mut best: Option<(usize, Scalar)> = None;
        for n in 0..keys.len() {
            let at = if reverse { keys.len() - 1 - n } else { n };
            let key = self.read(keys.sheet, keys.pos(at))?;
            if let Some(pat) = &pattern {
                if let Scalar::Text(t) = key
                    && self.wildcard(pat, &t)?
                {
                    return Ok(Some(at));
                }
                continue;
            }
            let cmp = key.cmp(needle);
            if cmp.is_eq() && !(legacy && mode == -1) {
                return Ok(Some(at));
            }
            if mode.abs() != 1 || std::mem::discriminant(&key) != std::mem::discriminant(needle) {
                continue;
            }
            let candidate = if mode < 0 { cmp.is_le() } else { cmp.is_ge() };
            if candidate
                && (legacy
                    || best.as_ref().is_none_or(|(_, prev)| {
                        if mode < 0 {
                            key.cmp(prev).is_gt()
                        } else {
                            key.cmp(prev).is_lt()
                        }
                    }))
            {
                best = Some((at, key));
            }
        }
        Ok(best.map(|(i, _)| i))
    }

    // Search modes 2/-2 require sorted keys. Visit only the logarithmic
    // sequence of comparisons and the final return cell.
    fn binary(
        &mut self,
        keys: Area,
        needle: &Scalar,
        mode: i8,
        descending: bool,
    ) -> Result<Option<usize>, CalcError> {
        let (mut lo, mut hi) = (0, keys.len());
        let mut best = None;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let key = self.read(keys.sheet, keys.pos(mid))?;
            let cmp = key.cmp(needle);
            if cmp.is_eq() {
                return Ok(Some(mid));
            }
            if (mode < 0 && cmp.is_lt() || mode > 0 && cmp.is_gt())
                && std::mem::discriminant(&key) == std::mem::discriminant(needle)
            {
                best = Some(mid);
            }
            if cmp.is_lt() != descending {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        Ok(best)
    }
}
