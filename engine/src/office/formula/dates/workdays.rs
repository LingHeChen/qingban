//! Workdays use Monday-first masks. Holiday bits index working dates in
//! travel order, so duplicate and weekend holidays never consume two days.
use super::*;

#[derive(Clone, Copy)]
struct Week(u8);

impl Week {
    fn new(value: Scalar) -> Result<Self, CalcError> {
        let mask = match value {
            Scalar::Text(text) => {
                if text.len() != 7 || !text.bytes().all(|b| matches!(b, b'0' | b'1')) {
                    return Err(Value);
                }
                text.bytes()
                    .enumerate()
                    .fold(0, |mask, (i, b)| mask | (u8::from(b == b'0') << i))
            }
            Scalar::Blank => 0b001_1111,
            other => {
                let weekend = match integer(other)? {
                    n @ 1..=7 => 1 << ((n + 4) % 7) | 1 << ((n + 5) % 7),
                    n @ 11..=17 => 1 << ((n - 5) % 7),
                    _ => return Err(Num),
                };
                0x7f ^ weekend
            }
        };
        Ok(Self(mask))
    }

    fn works(self, day: i64) -> bool {
        self.0 & (1 << weekday(day)) != 0
    }

    // Inclusive interval, in either direction. Count full weeks in one step.
    fn count(self, a: i64, b: i64) -> i64 {
        let start = a.min(b);
        let len = a.max(b) - start + 1;
        let weeks = len / 7 * i64::from(self.0.count_ones());
        let bits = u16::from(self.0);
        let tail = (bits | bits << 7) >> weekday(start) & ((1 << (len % 7)) - 1);
        weeks + i64::from(tail.count_ones())
    }

    fn advance(self, start: i64, days: i64, epoch: i64) -> Eval {
        if self.0 == 0 {
            return Err(Value);
        }
        if days == 0 {
            return serial(start, epoch);
        }
        let direction = days.signum();
        let per_week = i64::from(self.0.count_ones());
        let weeks = (days.abs() - 1) / per_week;
        let mut remaining = days.abs() - weeks * per_week;
        let mut day = start + direction * weeks * 7;
        for _ in 0..7 {
            day += direction;
            remaining -= i64::from(self.works(day));
            if remaining == 0 {
                return serial(day, epoch);
            }
        }
        Err(Num)
    }
}

// At most one bit per possible working date even for a million-cell range.
// A typical short holiday list needs only a handful of words.
#[derive(Default)]
struct Holidays(Vec<u64>);

impl Holidays {
    fn mark(&mut self, ordinal: usize) {
        let word = ordinal / 64;
        if self.0.len() <= word {
            self.0.resize(word + 1, 0);
        }
        self.0[word] |= 1 << (ordinal % 64);
    }

    fn len(&self) -> i64 {
        self.0.iter().map(|v| i64::from(v.count_ones())).sum()
    }

    // For WORKDAY, find the nth unmarked workday. Skip complete 64-day
    // blocks, then inspect just the relevant portion of the last block.
    fn adjust(&self, days: i64) -> i64 {
        let mut target = days.abs();
        for (i, mut mask) in self.0.iter().copied().enumerate() {
            let base = i as i64 * 64;
            let skipped = i64::from(mask.count_ones());
            if target + skipped > base + 64 {
                target += skipped;
                continue;
            }
            while mask != 0 && base + i64::from(mask.trailing_zeros()) < target {
                mask &= mask - 1;
                target += 1;
            }
            break;
        }
        target * days.signum()
    }
}

impl Calc<'_> {
    pub(super) fn workdays(&mut self, i: usize, name: &str, args: &[Expr], epoch: i64) -> Eval {
        let intl = name.ends_with(".INTL");
        let count = name.starts_with("NETWORKDAYS");
        if !(2..=3 + usize::from(intl)).contains(&args.len()) {
            return Err(Unsupported);
        }
        let start = date_number(self.eval(i, &args[0])?, epoch)? as i64;
        let second = self.eval(i, &args[1])?;
        let (days, end) = if count {
            (0, date_number(second, epoch)? as i64)
        } else {
            let n = integer(second)?;
            (
                n,
                match n.cmp(&0) {
                    Ordering::Less => epoch,
                    Ordering::Greater => LAST,
                    Ordering::Equal => start,
                },
            )
        };
        let week = if intl && args.len() > 2 {
            Week::new(self.eval(i, &args[2])?)?
        } else {
            Week::new(Scalar::Blank)?
        };
        let mut holidays = Holidays::default();
        if let Some(expr) = args.get(2 + usize::from(intl)) {
            let mut mark = |value| {
                if matches!(&value, Scalar::Blank)
                    || matches!(&value, Scalar::Text(s) if s.trim().is_empty())
                {
                    return Ok(());
                }
                let day = date_number(value, epoch)? as i64;
                if (start.min(end)..=start.max(end)).contains(&day)
                    && (count || day != start)
                    && week.works(day)
                {
                    let from = if count { start } else { start + days.signum() };
                    holidays.mark((week.count(from, day) - 1) as usize);
                }
                Ok::<_, CalcError>(())
            };
            if let Expr::Reference(r) = expr {
                let area = self.area(i, r)?;
                for n in 0..area.len() {
                    mark(self.read(area.sheet, area.pos(n))?)?;
                }
            } else {
                mark(self.eval(i, expr)?)?;
            }
        }
        if count {
            let total = week.count(start, end) - holidays.len();
            Scalar::num(if start > end { -total } else { total } as f64)
        } else {
            week.advance(start, holidays.adjust(days), epoch)
        }
    }
}
