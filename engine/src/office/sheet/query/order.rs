//! Keep one compact column per sort key and move only indices during sorting.
//! The text arena avoids a heap allocation per cell on large worksheets.
use super::*;

#[derive(Clone, Copy)]
enum Key {
    Number(f64),
    Text(u32, u32),
    Blank,
}

impl Key {
    fn read(field: &Field, text: &mut String) -> Self {
        if let Some(n) = field.number {
            return Self::Number(n);
        }
        let value = field.value.as_str();
        if value.is_empty() {
            return Self::Blank;
        }
        let start = text.len();
        if value.is_ascii() {
            text.push_str(value);
            text[start..].make_ascii_lowercase();
        } else if value.chars().any(char::is_uppercase) {
            text.push_str(&value.to_lowercase());
        } else {
            text.push_str(value);
        }
        Self::Text(start as u32, text.len() as u32)
    }

    fn compare(self, other: Self, desc: bool, text: &str) -> Ordering {
        use Key::*;
        let ord = match (self, other) {
            (Blank, Blank) => return Ordering::Equal,
            (Blank, _) => return Ordering::Greater,
            (_, Blank) => return Ordering::Less,
            (Number(a), Number(b)) => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
            (Text(a, end), Text(b, stop)) => {
                text[a as usize..end as usize].cmp(&text[b as usize..stop as usize])
            }
            (Number(_), _) => Ordering::Less,
            _ => Ordering::Greater,
        };
        if desc { ord.reverse() } else { ord }
    }
}

struct Column {
    slot: usize,
    descending: bool,
    keys: Vec<Key>,
}

pub(super) struct Order {
    columns: Vec<Column>,
    text: String,
    physical: Vec<u32>,
}

impl Order {
    pub(super) fn new(sort: &[(usize, bool)], index: impl Fn(usize) -> usize) -> Result<Self> {
        let mut seen = HashSet::new();
        let mut columns = Vec::with_capacity(sort.len());
        for &(col, descending) in sort {
            ensure!(seen.insert(col), "排序列重复，请选择不同的列");
            columns.push(Column {
                slot: index(col),
                descending,
                keys: Vec::new(),
            });
        }
        Ok(Self {
            columns,
            text: String::new(),
            physical: Vec::new(),
        })
    }

    pub(super) fn record(&mut self, row: usize, fields: &[Field]) -> Result<usize> {
        if self.columns.is_empty() {
            return Ok(row);
        }
        // Bound scratch space by the actual matched rows, not the sheet's
        // declared dimensions. An oversized query leaves the old view intact.
        let index = self.physical.len();
        let bytes = (index + 1).saturating_mul(self.columns.len() * size_of::<Key>());
        for col in &mut self.columns {
            let key = Key::read(&fields[col.slot], &mut self.text);
            ensure!(
                bytes.saturating_add(self.text.len()) <= 256 * 1024 * 1024,
                "排序内容过多，请先筛选行或减少排序列"
            );
            col.keys.push(key);
        }
        self.physical.push(row as u32);
        Ok(index)
    }

    pub(super) fn apply(&self, rows: &mut [usize]) {
        if self.columns.is_empty() {
            return;
        }
        let compare = |&a: &usize, &b: &usize| {
            for col in &self.columns {
                let order = col.keys[a].compare(col.keys[b], col.descending, &self.text);
                if !order.is_eq() {
                    return order;
                }
            }
            // Source order breaks ties, even when the last key is descending.
            a.cmp(&b)
        };
        #[cfg(feature = "engine")]
        {
            use rayon::slice::ParallelSliceMut;
            rows.par_sort_unstable_by(compare);
        }
        #[cfg(not(feature = "engine"))]
        rows.sort_unstable_by(compare);
        for row in rows {
            *row = self.physical[*row] as usize;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_keys_keep_source_ties_header_and_blanks_while_filtering_both_sheet_paths() -> Result<()>
    {
        let mut source = Book::read(Package::new(crate::Kind::Sheet.template().to_vec())?)?;
        source.sheets[0].paste(
            (0, 0),
            "报表\n部门\t分数\t级别\t状态\na\t3\tY\t有效\nB\t20\tY\t有效\nA\t=1+2\tX\t有效\na\t\tZ\t有效\na\t3\tX\t有效\nA\t10\tY\t有效\nA\t50\tY\t作废\nA\t99\tY\t有效\n\t33\tY\t有效",
        )?;
        source.sheets[0].set_rows_hidden(9..10, true)?;
        let bytes = source.bytes()?;
        for paged in [false, true] {
            let mut book =
                Book::read_directory(Package::new(bytes.clone())?, &LoadProgress::default())?;
            Arc::get_mut(&mut book.sheets[0].base)
                .unwrap()
                .pending
                .as_mut()
                .unwrap()
                .paged = paged;
            let mut q = Query {
                header: Some(1),
                rules: vec![Rule::picked(3, vec!["有效".into()], false)?],
                sort: vec![(0, false), (1, true), (2, false)],
                total: Some(1),
            };
            let progress = Progress::default();
            let first = book.project(0, &q, &progress)?;
            assert_eq!(book.sheets[0].data().paged.is_some(), paged);
            assert_eq!(first.rows.as_slice(), [1, 7, 4, 6, 2, 5, 3, 10]);
            assert_eq!((first.numbers, first.sum), (6, 72.));
            book.sheets[0].set((4, 1), "=11+1".into());
            q.sort.swap(0, 1);
            let second = book.project(0, &q, &progress)?;
            assert_eq!(second.rows.as_slice(), [1, 10, 3, 4, 7, 6, 2, 5]);
            assert_eq!(book.sheets[0].input((2, 0)), "a");
            q.sort.push((1, false));
            assert!(book.project(0, &q, &progress).is_err());
        }
        Ok(())
    }
}
