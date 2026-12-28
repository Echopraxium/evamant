use crate::{check_row, Broken, Part, Rule};
use std::borrow::Borrow;
use std::collections::{btree_map, BTreeMap};
use std::fmt;
use std::ops::{Index, RangeBounds};

/// Rows in the order of their keys, like a `BTreeMap`, whose changes can be undone.
///
/// Finds the first, the last, or all the rows between two keys without going through the others: best
/// price, next date, highest score. Use a [`Map`](crate::Map) if the order does not matter.
///
/// Read it with [`SortedMap::get`], [`SortedMap::iter`] or `map[&key]`. Change it inside
/// [`Store::atomic`](crate::Store::atomic), through [`SortedMapTx`].
#[derive(Clone)]
pub struct SortedMap<K, T> {
    rows: BTreeMap<K, T>,
    /// Keys in the order they changed, each with its row just before.
    journal: Vec<(K, Option<T>)>,
}

impl<K, T> SortedMap<K, T> {
    /// No rows.
    pub fn new() -> Self {
        BTreeMap::new().into()
    }
    /// Number of rows.
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    /// True if there are no rows.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
    /// All the rows, in the order of their keys.
    pub fn iter(&self) -> btree_map::Iter<'_, K, T> {
        self.rows.iter()
    }
}
impl<K: Ord, T> SortedMap<K, T> {
    /// The row with the smallest key.
    pub fn first(&self) -> Option<(&K, &T)> {
        self.rows.first_key_value()
    }
    /// The row with the largest key.
    pub fn last(&self) -> Option<(&K, &T)> {
        self.rows.last_key_value()
    }
    /// The rows whose keys are in this range, in order: `map.range(10..)`.
    ///
    /// # Panics
    ///
    /// If the range ends before it starts.
    pub fn range<Q: Ord + ?Sized, R: RangeBounds<Q>>(&self, range: R) -> btree_map::Range<'_, K, T>
    where
        K: Borrow<Q>,
    {
        self.rows.range(range)
    }
    /// The row with this key, if there is one.
    pub fn get<Q: Ord + ?Sized>(&self, key: &Q) -> Option<&T>
    where
        K: Borrow<Q>,
    {
        self.rows.get(key)
    }
    /// Is there a row with this key?
    pub fn contains_key<Q: Ord + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.rows.contains_key(key)
    }
}

impl<K, T> From<BTreeMap<K, T>> for SortedMap<K, T> {
    fn from(rows: BTreeMap<K, T>) -> Self {
        SortedMap { rows, journal: Vec::new() }
    }
}
impl<K, T> From<SortedMap<K, T>> for BTreeMap<K, T> {
    fn from(m: SortedMap<K, T>) -> Self {
        m.rows
    }
}
impl<K: Ord, T> FromIterator<(K, T)> for SortedMap<K, T> {
    fn from_iter<I: IntoIterator<Item = (K, T)>>(rows: I) -> Self {
        BTreeMap::from_iter(rows).into()
    }
}
impl<K, T> Default for SortedMap<K, T> {
    fn default() -> Self {
        Self::new()
    }
}
impl<K: fmt::Debug, T: fmt::Debug> fmt::Debug for SortedMap<K, T> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.rows.fmt(f)
    }
}
impl<K: PartialEq, T: PartialEq> PartialEq for SortedMap<K, T> {
    fn eq(&self, other: &Self) -> bool {
        self.rows == other.rows
    }
}
impl<K: Eq, T: Eq> Eq for SortedMap<K, T> {}
impl<K: Ord + Borrow<Q>, Q: Ord + ?Sized, T> Index<&Q> for SortedMap<K, T> {
    type Output = T;
    fn index(&self, key: &Q) -> &T {
        &self.rows[key]
    }
}
impl<'a, K, T> IntoIterator for &'a SortedMap<K, T> {
    type Item = (&'a K, &'a T);
    type IntoIter = btree_map::Iter<'a, K, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<K: Ord + Clone + fmt::Debug, T: Rule + Clone> Part for SortedMap<K, T> {
    type Tx<'a>
        = SortedMapTx<'a, K, T>
    where
        K: 'a,
        T: 'a;
    fn tx(&mut self) -> SortedMapTx<'_, K, T> {
        SortedMapTx { map: self }
    }
    fn check_changes(&self) -> Result<(), Broken> {
        self.journal.iter().try_for_each(|(k, _)| self.rows.get(k).map_or(Ok(()), |row| check_row(k, row)))
    }
    fn check_all(&self) -> Result<(), Broken> {
        self.rows.iter().try_for_each(|(k, row)| check_row(k, row))
    }
    fn rollback(&mut self) {
        while let Some((key, old)) = self.journal.pop() {
            match old {
                Some(row) => drop(self.rows.insert(key, row)),
                None => drop(self.rows.remove(&key)),
            }
        }
    }
    fn commit(&mut self) {
        self.journal.clear();
    }
}

/// Changes to a [`SortedMap`] in progress.
pub struct SortedMapTx<'a, K, T> {
    map: &'a mut SortedMap<K, T>,
}

impl<K: Ord + Clone, T: Clone> SortedMapTx<'_, K, T> {
    /// The row with the smallest key.
    pub fn first(&self) -> Option<(&K, &T)> {
        self.map.rows.first_key_value()
    }
    /// The row with the largest key.
    pub fn last(&self) -> Option<(&K, &T)> {
        self.map.rows.last_key_value()
    }
    /// The rows whose keys are in this range, in order: `map.range(10..)`.
    ///
    /// # Panics
    ///
    /// If the range ends before it starts.
    pub fn range<Q: Ord + ?Sized, R: RangeBounds<Q>>(&self, range: R) -> btree_map::Range<'_, K, T>
    where
        K: Borrow<Q>,
    {
        self.map.rows.range(range)
    }
    /// Number of rows.
    pub fn len(&self) -> usize {
        self.map.len()
    }
    /// True if there are no rows.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
    /// All the rows, in the order of their keys, to read them.
    pub fn iter(&self) -> btree_map::Iter<'_, K, T> {
        self.map.iter()
    }
    /// The row with this key, if there is one.
    pub fn get<Q: Ord + ?Sized>(&self, key: &Q) -> Option<&T>
    where
        K: Borrow<Q>,
    {
        self.map.get(key)
    }
    /// Is there a row with this key?
    pub fn contains_key<Q: Ord + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.map.contains_key(key)
    }
    /// The row with this key, to change it, if there is one.
    pub fn get_mut<Q: Ord + ?Sized>(&mut self, key: &Q) -> Option<&mut T>
    where
        K: Borrow<Q>,
    {
        let SortedMap { rows, journal } = &mut *self.map;
        // Changing the same row several times in a row is common: its first value is enough.
        if !matches!(journal.last(), Some((last, Some(_))) if last.borrow() == key) {
            let (key, row) = rows.get_key_value(key)?;
            journal.push((key.clone(), Some(row.clone())));
        }
        rows.get_mut(key)
    }
    /// Adds a row, or replaces the one with this key. Returns the row replaced.
    pub fn insert(&mut self, key: K, row: T) -> Option<T> {
        let old = self.map.rows.get(&key).cloned();
        self.map.journal.push((key.clone(), old.clone()));
        self.map.rows.insert(key, row);
        old
    }
    /// Removes the row with this key, and returns it.
    pub fn remove<Q: Ord + ?Sized>(&mut self, key: &Q) -> Option<T>
    where
        K: Borrow<Q>,
    {
        let row = self.map.rows.get(key)?.clone();
        self.map.journal.extend(self.map.rows.remove_entry(key).map(|(k, old)| (k, Some(old))));
        Some(row)
    }
}
