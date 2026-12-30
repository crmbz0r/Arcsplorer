//! Which rows are selected.

use std::collections::HashSet;
use std::hash::{BuildHasherDefault, Hasher};

use arcsplorer::search::Row;

/// Rows are two small numbers; this is much quicker than the default hasher
/// when a million of them get selected.
#[derive(Default)]
pub struct RowHasher(u64);
impl Hasher for RowHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, b: &[u8]) {
        b.iter().for_each(|b| self.write_u32(*b as u32));
    }
    fn write_u32(&mut self, n: u32) {
        self.0 = (self.0.rotate_left(26) ^ n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}
type Set = HashSet<Row, BuildHasherDefault<RowHasher>>;

#[derive(Default)]
pub struct Selection {
    set: Set,
    /// The row with the keyboard focus; its preview is shown.
    pub cursor: Option<Row>,
    /// Where a Shift range starts.
    anchor: Option<Row>,
    /// The total size has to be added up again.
    pub stale: bool,
    bytes: u64,
}

impl Selection {
    pub fn len(&self) -> usize {
        self.set.len()
    }
    pub fn has(&self, r: Row) -> bool {
        self.set.contains(&r)
    }
    pub fn rows(&self) -> impl Iterator<Item = Row> + '_ {
        self.set.iter().copied()
    }
    pub fn in_order(&self, rows: &[Row]) -> Vec<Row> {
        rows.iter().copied().filter(|r| self.set.contains(r)).collect()
    }
    pub fn cursor_at(&self, rows: &[Row]) -> Option<usize> {
        self.cursor.and_then(|c| rows.iter().position(|r| *r == c))
    }

    /// A click, or the keyboard cursor arriving at a row.
    pub fn click(&mut self, rows: &[Row], at: usize, ctrl: bool, shift: bool) {
        let Some(row) = rows.get(at).copied() else { return };
        self.stale = true;
        self.cursor = Some(row);
        let from = self.anchor.and_then(|a| rows.iter().position(|r| *r == a));
        match (shift, from) {
            (true, Some(from)) => {
                if !ctrl {
                    self.set.clear();
                }
                self.set.extend(&rows[from.min(at)..=from.max(at)]);
            }
            _ => {
                self.anchor = Some(row);
                if !ctrl {
                    self.set.clear();
                }
                if !self.set.insert(row) {
                    self.set.remove(&row);
                }
            }
        }
    }
    pub fn all(&mut self, rows: &[Row]) {
        self.set.reserve(rows.len());
        self.set.extend(rows);
        self.stale = true;
        if self.cursor.is_none() {
            self.cursor = rows.first().copied();
            self.anchor = self.cursor;
        }
    }
    pub fn clear(&mut self) {
        self.set.clear();
        self.stale = true;
    }

    /// Rows that a search hides are deselected, so that Delete and Export only
    /// ever touch what can be seen.
    pub fn keep_visible(&mut self, rows: &[Row]) {
        self.stale = true;
        if self.set.is_empty() && self.cursor.is_none() {
            return;
        }
        let mut seen = [false; 2];
        let mut kept = Set::default();
        for r in rows {
            if self.set.contains(r) {
                kept.insert(*r);
            }
            seen[0] |= self.cursor == Some(*r);
            seen[1] |= self.anchor == Some(*r);
        }
        self.set = kept;
        if !seen[0] {
            self.cursor = None;
        }
        if !seen[1] {
            self.anchor = None;
        }
    }
    pub fn remap(&mut self, f: impl Fn(Row) -> Option<Row>) {
        self.set = self.set.iter().filter_map(|r| f(*r)).collect();
        self.cursor = self.cursor.and_then(&f);
        self.anchor = self.anchor.and_then(&f);
        self.stale = true;
    }
    pub fn bytes(&mut self, size: impl Fn(Row) -> u64) -> u64 {
        if std::mem::take(&mut self.stale) {
            self.bytes = self.set.iter().map(|r| size(*r)).sum();
        }
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(n: u32) -> Vec<Row> {
        (0..n).map(|file| Row { arc: file % 3, file }).collect()
    }
    fn picked(s: &Selection, r: &[Row]) -> Vec<u32> {
        s.in_order(r).iter().map(|r| r.file).collect()
    }

    #[test]
    fn clicks() {
        let r = rows(10);
        let mut s = Selection::default();
        s.click(&r, 2, false, false);
        s.click(&r, 5, false, true);
        assert_eq!(picked(&s, &r), [2, 3, 4, 5]);
        // A new range replaces the old one but starts at the same row.
        s.click(&r, 0, false, true);
        assert_eq!(picked(&s, &r), [0, 1, 2]);
        s.click(&r, 7, true, false);
        s.click(&r, 1, true, false);
        assert_eq!(picked(&s, &r), [0, 2, 7]);
        s.click(&r, 3, true, true);
        assert_eq!(picked(&s, &r), [0, 1, 2, 3, 7]);
        s.click(&r, 4, false, false);
        assert_eq!(picked(&s, &r), [4]);
        s.all(&r);
        assert_eq!(s.len(), 10);
        s.keep_visible(&r[..3]);
        assert_eq!((picked(&s, &r), s.cursor), (vec![0, 1, 2], None));
    }

    #[test]
    fn a_million_rows() {
        let r = rows(1_000_000);
        let mut s = Selection::default();
        s.all(&r);
        assert_eq!(s.len(), r.len());
    }
}
