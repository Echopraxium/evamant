use crate::{check, Broken, Part, Row, Rule};
use std::fmt;
use std::ops::{Index, IndexMut};

/// Rows in order, like a `Vec`, whose changes can be undone.
///
/// Read it with [`Table::iter`], [`Table::get`] or `table[i]`. Change it inside
/// [`Store::atomic`](crate::Store::atomic), through [`TableTx`].
#[derive(Clone)]
pub struct Table<T> {
    rows: Vec<T>,
    journal: Vec<Undo<T>>,
}

#[derive(Clone)]
enum Undo<T> {
    /// Row `.0` was `.1`.
    Set(usize, T),
    /// A row was added at the end, at this place.
    Push(usize),
    /// This last row was removed.
    Pop(T),
    /// Row `.0` was `.1`, removed; the last row took its place.
    SwapRemove(usize, T),
}

impl<T> Table<T> {
    /// No rows.
    pub fn new() -> Self {
        Vec::new().into()
    }
    /// Number of rows.
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    /// True if there are no rows.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
    /// Row `i`, if there is one.
    pub fn get(&self, i: usize) -> Option<&T> {
        self.rows.get(i)
    }
    /// All the rows, in order.
    pub fn iter(&self) -> std::slice::Iter<'_, T> {
        self.rows.iter()
    }
    /// All the rows.
    pub fn as_slice(&self) -> &[T] {
        &self.rows
    }
}

impl<T> From<Vec<T>> for Table<T> {
    fn from(rows: Vec<T>) -> Self {
        Table { rows, journal: Vec::new() }
    }
}
impl<T> From<Table<T>> for Vec<T> {
    fn from(t: Table<T>) -> Self {
        t.rows
    }
}
impl<T> FromIterator<T> for Table<T> {
    fn from_iter<I: IntoIterator<Item = T>>(rows: I) -> Self {
        Vec::from_iter(rows).into()
    }
}
impl<T> Default for Table<T> {
    fn default() -> Self {
        Self::new()
    }
}
impl<T: fmt::Debug> fmt::Debug for Table<T> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.rows.fmt(f)
    }
}
impl<T: PartialEq> PartialEq for Table<T> {
    fn eq(&self, other: &Self) -> bool {
        self.rows == other.rows
    }
}
impl<T: Eq> Eq for Table<T> {}
impl<T> Index<usize> for Table<T> {
    type Output = T;
    #[inline]
    fn index(&self, i: usize) -> &T {
        &self.rows[i]
    }
}
impl<'a, T> IntoIterator for &'a Table<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<T: Rule> Table<T> {
    fn check_row(&self, i: usize) -> Result<(), Broken> {
        self.rows.get(i).map_or(Ok(()), check).map_err(|b| b.in_row(Row::Number(i)))
    }
}

impl<T: Rule + Clone> Part for Table<T> {
    type Tx<'a>
        = TableTx<'a, T>
    where
        T: 'a;
    fn tx(&mut self) -> TableTx<'_, T> {
        TableTx { table: self }
    }
    fn check_changes(&self) -> Result<(), Broken> {
        self.journal.iter().try_for_each(|u| match u {
            // Every place where a row changed or arrived. It may have gone since.
            Undo::Set(i, _) | Undo::Push(i) | Undo::SwapRemove(i, _) => self.check_row(*i),
            Undo::Pop(_) => Ok(()),
        })
    }
    fn check_all(&self) -> Result<(), Broken> {
        (0..self.len()).try_for_each(|i| self.check_row(i))
    }
    fn rollback(&mut self) {
        while let Some(u) = self.journal.pop() {
            match u {
                Undo::Set(i, old) => self.rows[i] = old,
                Undo::Push(_) => drop(self.rows.pop()),
                Undo::Pop(old) => self.rows.push(old),
                Undo::SwapRemove(i, old) if i == self.rows.len() => self.rows.push(old),
                Undo::SwapRemove(i, old) => {
                    let last = std::mem::replace(&mut self.rows[i], old);
                    self.rows.push(last);
                }
            }
        }
    }
    fn commit(&mut self) {
        self.journal.clear();
    }
}

/// Changes to a [`Table`] in progress. `table[i].field = x` works, and is noted in the journal.
pub struct TableTx<'a, T> {
    table: &'a mut Table<T>,
}

impl<T: Clone> TableTx<'_, T> {
    /// Number of rows.
    pub fn len(&self) -> usize {
        self.table.len()
    }
    /// True if there are no rows.
    pub fn is_empty(&self) -> bool {
        self.table.is_empty()
    }
    /// Row `i`, if there is one.
    pub fn get(&self, i: usize) -> Option<&T> {
        self.table.get(i)
    }
    /// All the rows, in order, to read them.
    pub fn iter(&self) -> std::slice::Iter<'_, T> {
        self.table.iter()
    }
    /// Row `i`, to change it, if there is one.
    #[inline]
    pub fn get_mut(&mut self, i: usize) -> Option<&mut T> {
        let Table { rows, journal } = &mut *self.table;
        let row = rows.get_mut(i)?;
        // Changing the same row several times in a row is common: its first value is enough.
        if !matches!(journal.last(), Some(Undo::Set(last, _)) if *last == i) {
            journal.push(Undo::Set(i, row.clone()));
        }
        Some(row)
    }
    /// All the rows, in order, to change them. Each row met is copied to the journal, changed or not:
    /// to change a few, go through their numbers.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        let Table { rows, journal } = &mut *self.table;
        rows.iter_mut().enumerate().map(|(i, row)| {
            journal.push(Undo::Set(i, row.clone()));
            row
        })
    }
    /// Adds a row at the end, and returns its number.
    pub fn push(&mut self, row: T) -> usize {
        let i = self.table.rows.len();
        self.table.rows.push(row);
        self.table.journal.push(Undo::Push(i));
        i
    }
    /// Removes the last row.
    pub fn pop(&mut self) -> Option<T> {
        let row = self.table.rows.last()?.clone();
        self.table.journal.extend(self.table.rows.pop().map(Undo::Pop));
        Some(row)
    }
    /// Removes row `i`; the last row takes its place.
    ///
    /// # Panics
    ///
    /// If there is no row `i`.
    pub fn swap_remove(&mut self, i: usize) -> T {
        let row = self.table.rows[i].clone();
        let old = self.table.rows.swap_remove(i);
        self.table.journal.push(Undo::SwapRemove(i, old));
        row
    }
}

impl<T: Clone> Index<usize> for TableTx<'_, T> {
    type Output = T;
    #[inline]
    fn index(&self, i: usize) -> &T {
        &self.table.rows[i]
    }
}
impl<T: Clone> IndexMut<usize> for TableTx<'_, T> {
    #[inline]
    fn index_mut(&mut self, i: usize) -> &mut T {
        let len = self.len();
        self.get_mut(i).unwrap_or_else(|| panic!("no row {i} in a table of {len}"))
    }
}
