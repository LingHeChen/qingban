//! Scalar consumers of UNIQUE. Spill results are deliberately unsupported:
//! this evaluator never writes to neighbouring cells.
use super::*;

#[derive(Eq, PartialEq, Hash)]
enum Key {
    Number(u64),
    Text(String),
    Bool(bool),
    Blank,
}

impl Calc<'_> {
    pub(super) fn range_size(&mut self, i: usize, name: &str, arg: &Expr) -> Eval {
        let a = self.reference(i, arg)?;
        #[cfg(feature = "mcp")]
        if self.allowed.is_some() {
            for n in 0..a.len() {
                self.check_reference(a.sheet, a.pos(n))?;
            }
        }
        let len = if name == "COLUMNS" {
            a.cols
        } else {
            a.shape().0
        };
        Scalar::num(len as f64)
    }
    pub(super) fn count_unique(&mut self, i: usize, name: &str, args: &[Expr]) -> Eval {
        if !(1..=3).contains(&args.len()) {
            return Err(Unsupported);
        }
        let a = self.reference(i, &args[0])?;
        let by_col = args.len() > 1 && self.eval(i, &args[1])?.numeric()? != 0.;
        let once = args.len() > 2 && self.eval(i, &args[2])?.numeric()? != 0.;
        if a.whole || if by_col { a.rows != 1 } else { a.cols != 1 } {
            return Err(Unsupported);
        }
        let mut seen = HashMap::<Key, bool>::new();
        let mut bytes = 0usize;
        for n in 0..a.len() {
            let key = match self.read(a.sheet, a.pos(n))? {
                Scalar::Number(x) => Key::Number(if x == 0. { 0 } else { x.to_bits() }),
                Scalar::Bool(b) => Key::Bool(b),
                Scalar::Blank => Key::Blank,
                Scalar::Text(t) => Key::Text(t.to_lowercase()),
            };
            match seen.entry(key) {
                std::collections::hash_map::Entry::Occupied(mut e) => *e.get_mut() = false,
                std::collections::hash_map::Entry::Vacant(e) => {
                    if let Key::Text(t) = e.key() {
                        bytes += t.len();
                    }
                    e.insert(true);
                }
            }
            if seen.len() > 262_144 || bytes > 16 * 1024 * 1024 {
                return Err(Limit);
            }
        }
        let count = if once {
            seen.values().filter(|v| **v).count()
        } else {
            seen.len()
        };
        if count == 0 {
            return Err(Unsupported);
        }
        Scalar::num(if name == "COUNTA" || (name == "COLUMNS") == by_col {
            count as f64
        } else {
            1.
        })
    }
}
