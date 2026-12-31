use super::{Start, date_tree::DateTree};

#[derive(Clone)]
pub(super) struct DateTreeIter<'a> {
    tree: &'a DateTree,
    next: Option<usize>,
    offset: usize,
}

impl<'a> DateTreeIter<'a> {
    pub(super) const fn new(tree: &'a DateTree, next: Option<usize>, offset: usize) -> Self {
        Self { tree, next, offset }
    }
}

impl Iterator for DateTreeIter<'_> {
    type Item = Start;

    fn next(&mut self) -> Option<Self::Item> {
        let index = self.next?;
        let (value, len) = self.tree.value(index, self.offset);
        // #[gamma::skip(stmt.delete_assign, literal.int_decrement, tag = "timeout", reason = "Leaving the offset unchanged returns the same date indefinitely.")]
        self.offset += 1;
        if self.offset == len {
            // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "Resetting the offset without advancing the block repeats that block indefinitely.")]
            self.next = self.tree.successor(index);
            self.offset = 0;
        }
        Some(value)
    }
}
