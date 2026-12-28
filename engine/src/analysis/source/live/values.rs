//! One evaluator per authorized view. A combined physical scan must never
//! share its formula results between different sets of allowed cells.
use super::*;
use crate::office::formula::{Calc, CalcError, CalcScope, Scalar};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FormulaState {
    Plain,
    Cached,
    Calculated,
    Unavailable,
}

pub struct ReadValue<'a> {
    pub value: Cow<'a, str>,
    pub state: FormulaState,
}

pub struct LiveValues<'a> {
    sheet: &'a Sheet,
    calc: Calc<'a>,
    changed: bool,
}

impl<'a> LiveValues<'a> {
    pub fn selection(sheet: &'a Sheet, window: Window<'a>, stop: &'a AtomicBool) -> Result<Self> {
        Self::new(sheet, Some(window), &[], stop)
    }

    pub(super) fn new(
        sheet: &'a Sheet,
        window: Option<Window<'a>>,
        sheets: &'a [Sheet],
        stop: &'a AtomicBool,
    ) -> Result<Self> {
        let calc = if let Some(w) = window {
            w.validate()?;
            let rows = w.visible.map(|visible| {
                let mut mask = vec![false; ROWS];
                for &r in &visible[w.lo.0..=w.hi.0] {
                    mask[r] = true;
                }
                mask
            });
            Calc::new(sheet).restricted(CalcScope {
                lo: w.lo,
                hi: w.hi,
                columns: w.columns,
                rows,
            })
        } else if !sheets.is_empty() {
            let index = sheets
                .iter()
                .position(|s| std::ptr::eq(s, sheet))
                .context("工作表不在授权范围内")?;
            Calc::with_siblings(sheet, &sheets[..index], &sheets[index + 1..])
        } else {
            Calc::new(sheet)
        };
        let changed = calc.needs_recalc() || sheets.iter().any(Sheet::values_changed);
        Ok(Self {
            sheet,
            calc: calc.cancellable(stop),
            changed,
        })
    }

    pub fn get(&mut self, at: Coord) -> Result<ReadValue<'a>> {
        ensure!(self.calc.permits(at), "单元格不在授权选区内");
        let (raw, formula) = self.sheet.analysis_value(at);
        Ok(self.resolve(at, raw, formula))
    }

    pub(super) fn resolve<'b>(
        &mut self,
        at: Coord,
        raw: Cow<'b, str>,
        formula: bool,
    ) -> ReadValue<'b> {
        use FormulaState::*;
        if !formula {
            return ReadValue {
                value: raw,
                state: Plain,
            };
        }
        if !self.changed && !raw.is_empty() {
            return ReadValue {
                value: raw,
                state: Cached,
            };
        }
        let result = match self.calc.value(at) {
            Ok(Scalar::Number(n)) => n.to_string(),
            Ok(Scalar::Bool(b)) => if b { "TRUE" } else { "FALSE" }.into(),
            Ok(Scalar::Text(s)) => s,
            Ok(Scalar::Blank) => String::new(),
            Err(
                e @ (CalcError::Divide
                | CalcError::Empty
                | CalcError::Value
                | CalcError::Ref
                | CalcError::Num),
            ) => e.label().into(),
            Err(_) => {
                return ReadValue {
                    value: Cow::Borrowed(""),
                    state: Unavailable,
                };
            }
        };
        ReadValue {
            value: Cow::Owned(result),
            state: Calculated,
        }
    }
}

/// Convenience for an unrestricted, single-sheet snapshot.
pub fn cell_value(sh: &Sheet, at: Coord) -> (Cow<'_, str>, bool) {
    let mut reader = LiveValues {
        sheet: sh,
        changed: sh.values_changed(),
        calc: Calc::new(sh),
    };
    let (raw, formula) = sh.analysis_value(at);
    (reader.resolve(at, raw, formula).value, formula)
}
