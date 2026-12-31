#[path = "date_node.rs"]
mod date_node;

use super::{Error, Start, date_tree_iter::DateTreeIter};
use crate::core::{CivilDateTime, Timestamp};
use alloc::vec::Vec;
use core::{
    fmt,
    hash::{Hash, Hasher},
};
use date_node::DateNode;

const BLOCK: usize = 128;

/// Each AVL node holds a sorted block. Equal local readings stay in one block in arrival order.
#[derive(Clone, Default)]
pub(super) struct DateTree {
    nodes: Vec<DateNode>,
    root: Option<usize>,
    first: usize,
    last: usize,
    last_key: u64,
    len: usize,
}

impl DateTree {
    pub(super) fn insert(&mut self, value: Start, limit: usize) -> Result<(), Error> {
        if self.root.is_none() {
            if limit == 0 {
                return Err(Error::Capacity);
            }
            let mut values = Vec::new();
            // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "Vec grows an empty Start buffer to four slots for both one and two requested entries.")]
            values.try_reserve(1).map_err(|_error| Error::Capacity)?;
            values.push(value);
            self.nodes
                .try_reserve_exact(1)
                .map_err(|_error| Error::Capacity)?;
            self.add_block(values);
            self.len = 1;
            return Ok(());
        }
        let key = value.local.key();
        let (block, pos) = if self.last_key < key {
            let values = &mut self.nodes[self.last].values;
            if values.len() < BLOCK && self.len < limit {
                values.try_reserve(1).map_err(|_error| Error::Capacity)?;
                values.push(value);
                self.last_key = key;
                self.len += 1;
                return Ok(());
            }
            (self.last, values.len())
        } else if key < self.nodes[self.first].first_key {
            (self.first, 0)
        } else {
            let block = self.block_for(value.local);
            let values = &self.nodes[block].values;
            let pos = values.partition_point(|v| v.local.key() <= key);
            if values[..pos]
                .iter()
                .rev()
                .take_while(|v| v.local == value.local)
                .any(|v| *v == value)
            {
                return Ok(());
            }
            (block, pos)
        };
        if self.len == limit {
            return Err(Error::Capacity);
        }
        let values = &mut self.nodes[block].values;
        if values.len() < BLOCK {
            values.try_reserve(1).map_err(|_error| Error::Capacity)?;
            values.insert(pos, value);
            if pos == 0 {
                self.nodes[block].first_key = key;
            }
        } else {
            self.split(block, pos, value)?;
        }
        self.len += 1;
        Ok(())
    }

    #[cfg(test)]
    fn begin(&self, index: usize) -> CivilDateTime {
        self.nodes[index].values[0].local
    }

    fn end(&self, index: usize) -> CivilDateTime {
        self.nodes[index]
            .values
            .last()
            .expect("nonempty block")
            .local
    }

    fn block_for(&self, local: CivilDateTime) -> usize {
        let mut found = self.first;
        let mut next = self.root;
        while let Some(index) = next {
            #[cfg(test)]
            tests::READS.with(|count| count.set(count.get() + 1));
            if self.nodes[index].first_key <= local.key() {
                found = index;
                // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "Without right descent the search repeats the same lower bound forever.")]
                next = self.nodes[index].right;
            } else {
                // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "Without left descent the search repeats the same upper bound forever.")]
                next = self.nodes[index].left;
            }
        }
        found
    }

    fn split(&mut self, block: usize, pos: usize, value: Start) -> Result<(), Error> {
        // Finish both fallible reservations before changing a date or a link.
        self.nodes
            .try_reserve(1)
            .map_err(|_error| Error::Capacity)?;
        let mut new = Vec::new();
        new.try_reserve_exact(BLOCK)
            .map_err(|_error| Error::Capacity)?;
        if (block == self.last && value.local > self.end(block)) || pos == 0 {
            new.push(value);
        } else {
            let values = &mut self.nodes[block].values;
            let mut cut = BLOCK / 2;
            // At most one entry per time domain can share this local reading.
            while values[cut - 1].local == values[cut].local {
                // #[gamma::skip(stmt.delete_assign, literal.int_decrement, tag = "timeout", reason = "A stationary split point never advances past equal local readings.")]
                cut += 1;
            }
            new.extend_from_slice(&values[cut..]);
            values.truncate(cut);
            if pos <= cut {
                values.insert(pos, value);
            } else {
                new.insert(pos - cut, value);
            }
        }
        self.add_block(new);
        Ok(())
    }

    fn add_block(&mut self, values: Vec<Start>) {
        let index = self.nodes.len();
        self.nodes.push(DateNode {
            first_key: values[0].local.key(),
            values,
            left: None,
            right: None,
            parent: None,
            height: 1,
        });
        // #[gamma::skip(relational.lt_to_le, tag = "equivalent", reason = "Block keys are distinct; equality on the initial block would assign first to itself.")]
        if self.nodes[index].first_key < self.nodes[self.first].first_key {
            self.first = index;
        }
        // #[gamma::skip(relational.gt_to_ge, tag = "equivalent", reason = "Block keys are distinct; equality on the initial block would assign last to itself.")]
        if self.nodes[index].first_key > self.nodes[self.last].first_key {
            self.last = index;
        }
        self.last_key = self.end(self.last).key();
        self.root = Some(self.insert_node(self.root, index, None));
    }

    fn insert_node(&mut self, root: Option<usize>, index: usize, parent: Option<usize>) -> usize {
        let Some(root) = root else {
            self.nodes[index].parent = parent;
            return index;
        };
        // #[gamma::skip(relational.lt_to_le, tag = "equivalent", reason = "A split keeps equal local readings together, so a new block cannot share an existing key.")]
        if self.nodes[index].first_key < self.nodes[root].first_key {
            let child = self.insert_node(self.nodes[root].left, index, Some(root));
            self.nodes[root].left = Some(child);
        } else {
            let child = self.insert_node(self.nodes[root].right, index, Some(root));
            self.nodes[root].right = Some(child);
        }
        self.update(root);
        let balance = self.balance(root);
        if balance > 1 {
            let left = self.nodes[root]
                .left
                .expect("positive balance requires a left child");
            if
            // #[gamma::skip(relational.lt_to_le, tag = "equivalent", reason = "During insertion, a child of a newly left-heavy AVL node cannot have zero balance.")]
            self.balance(left) <
                // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "During insertion, a child of a newly left-heavy AVL node cannot have zero balance.")]
                0
            {
                let child = self.rotate_left(left);
                self.nodes[root].left = Some(child);
            }
            self.rotate_right(root)
        } else if balance < -1 {
            let right = self.nodes[root]
                .right
                .expect("negative balance requires a right child");
            if
            // #[gamma::skip(relational.gt_to_ge, tag = "equivalent", reason = "During insertion, a child of a newly right-heavy AVL node cannot have zero balance.")]
            self.balance(right) > 0 {
                let child = self.rotate_right(right);
                self.nodes[root].right = Some(child);
            }
            self.rotate_left(root)
        } else {
            root
        }
    }

    fn height(&self, index: Option<usize>) -> u8 {
        index.map_or(0, |index| self.nodes[index].height)
    }

    fn balance(&self, index: usize) -> i16 {
        i16::from(self.height(self.nodes[index].left))
            - i16::from(self.height(self.nodes[index].right))
    }

    fn update(&mut self, index: usize) {
        self.nodes[index].height = 1 + self
            .height(self.nodes[index].left)
            .max(self.height(self.nodes[index].right));
    }

    fn rotate_left(&mut self, root: usize) -> usize {
        let next = self.nodes[root]
            .right
            .expect("left rotation requires a right child");
        self.nodes[root].right = self.nodes[next].left;
        if let Some(child) = self.nodes[root].right {
            self.nodes[child].parent = Some(root);
        }
        self.nodes[next].parent = self.nodes[root].parent;
        self.nodes[next].left = Some(root);
        self.nodes[root].parent = Some(next);
        self.update(root);
        // #[gamma::skip(stmt.delete_call, tag = "equivalent", reason = "A single insertion rotation preserves the promoted node's height; a double rotation recomputes it before the node is used.")]
        self.update(next);
        next
    }

    fn rotate_right(&mut self, root: usize) -> usize {
        let next = self.nodes[root]
            .left
            .expect("right rotation requires a left child");
        self.nodes[root].left = self.nodes[next].right;
        if let Some(child) = self.nodes[root].left {
            self.nodes[child].parent = Some(root);
        }
        self.nodes[next].parent = self.nodes[root].parent;
        self.nodes[next].right = Some(root);
        self.nodes[root].parent = Some(next);
        self.update(root);
        // #[gamma::skip(stmt.delete_call, tag = "equivalent", reason = "A single insertion rotation preserves the promoted node's height; a double rotation recomputes it before the node is used.")]
        self.update(next);
        next
    }

    fn first(&self, mut index: Option<usize>) -> Option<usize> {
        while let Some(left) = index.and_then(|index| self.nodes[index].left) {
            // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
            index = Some(left);
        }
        index
    }

    // #[gamma::skip(parameter.default_shadow, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
    pub(super) fn successor(&self, index: usize) -> Option<usize> {
        if self.nodes[index].right.is_some() {
            return self.first(self.nodes[index].right);
        }
        let mut current = index;
        while let Some(parent) = self.nodes[current].parent {
            // #[gamma::skip(cond.always_true, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
            if self.nodes[parent].left == Some(current) {
                return Some(parent);
            }
            // #[gamma::skip(stmt.delete_assign, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
            // #[gamma::skip(assign_value.default, tag = "outofmem", reason = "written by cargo gamma suppress 2026-12-31")]
            current = parent;
        }
        // #[gamma::skip(option.none_to_some, tag = "timeout", reason = "written by cargo gamma suppress 2026-12-31")]
        None
    }

    pub(super) fn value(&self, index: usize, offset: usize) -> (Start, usize) {
        #[cfg(test)]
        tests::READS.with(|count| count.set(count.get() + 1));
        let values = &self.nodes[index].values;
        (values[offset], values.len())
    }

    pub(super) fn iter(&self) -> DateTreeIter<'_> {
        DateTreeIter::new(self, self.root.map(|_| self.first), 0)
    }

    pub(super) fn contains_local(&self, local: CivilDateTime) -> bool {
        self.root.is_some()
            && self.nodes[self.block_for(local)]
                .values
                .binary_search_by_key(&local, |v| v.local)
                .is_ok()
    }

    pub(super) fn after(&self, after: Timestamp) -> DateTreeIter<'_> {
        if self.root.is_none() {
            return self.iter();
        }
        let Ok(local) = CivilDateTime::from_unix_seconds(after.0) else {
            return if
            // #[gamma::skip(relational.lt_to_le, literal.int_increment, tag = "equivalent", reason = "Epoch zero converts successfully and cannot reach this out-of-calendar branch.")]
            after.0 < 0 {
                self.iter()
            } else {
                // #[gamma::skip(literal.int_increment, tag = "equivalent", reason = "An exhausted iterator has no block and never reads its starting offset.")]
                DateTreeIter::new(self, None, 0)
            };
        };
        let index = if self.nodes[self.last].first_key <= local.key() {
            #[cfg(test)]
            tests::READS.with(|count| count.set(count.get() + 1));
            self.last
        } else {
            self.block_for(local)
        };
        let values = &self.nodes[index].values;
        let offset = values.partition_point(|v| v.local <= local);
        if offset == values.len() {
            DateTreeIter::new(self, self.successor(index), 0)
        } else {
            DateTreeIter::new(self, Some(index), offset)
        }
    }
}

impl PartialEq for DateTree {
    fn eq(&self, other: &Self) -> bool {
        // #[gamma::skip(logical.and_remove_left, tag = "equivalent", reason = "Iterator equality already rejects unequal stream lengths.")]
        self.len == other.len && self.iter().eq(other.iter())
    }
}
impl Eq for DateTree {}
impl Hash for DateTree {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.len.hash(state);
        for value in self.iter() {
            value.hash(state);
        }
    }
}
impl fmt::Debug for DateTree {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::{BLOCK, DateTree};
    use crate::{
        core::{CivilDateTime, Timestamp, Utc},
        rrule::{Error, Start, TimeDomain},
    };
    use std::{
        cell::Cell,
        collections::hash_map::DefaultHasher,
        hash::{Hash as _, Hasher as _},
        vec::Vec,
    };
    use std::{format, println, thread_local};

    #[test]
    fn each_small_insertion_preserves_balance_and_tree_value_identity() {
        let local = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("date");
        let value = |second| {
            Start::new(
                local.checked_add_seconds(second).expect("date"),
                TimeDomain::Utc,
            )
        };
        for order in [
            [0, 1, 2, 3, 4],
            [4, 3, 2, 1, 0],
            [3, 1, 2, 0, 4],
            [1, 3, 2, 4, 0],
            [4, 1, 3, 0, 2],
        ] {
            let mut tree = DateTree::default();
            for second in order {
                tree.insert(value(second), 5).expect("insert");
                assert_balanced(&tree);
                assert_eq!(tree.nodes.len(), 1, "small inputs share one block");
            }
            let mut different = DateTree::default();
            for second in [0, 1, 2, 3, 5] {
                different.insert(value(second), 5).expect("insert");
            }
            assert_ne!(tree, different);
            assert_ne!(tree, DateTree::default());
            let hash = |value: &DateTree| {
                let mut state = DefaultHasher::new();
                value.hash(&mut state);
                state.finish()
            };
            assert_ne!(hash(&tree), hash(&different), "hash includes values");
            let mut same_values_different_domain = DateTree::default();
            for second in 0..5 {
                same_values_different_domain
                    .insert(Start::new(value(second).local, TimeDomain::Zoned), 5)
                    .expect("insert");
            }
            assert_ne!(tree, same_values_different_domain);
            assert_ne!(hash(&tree), hash(&same_values_different_domain));
            let expected = [value(0), value(1), value(2), value(3), value(4)];
            let mut state = DefaultHasher::new();
            expected.len().hash(&mut state);
            for value in expected {
                value.hash(&mut state);
            }
            assert_eq!(
                hash(&tree),
                state.finish(),
                "hash matches sorted length and values"
            );
        }
    }

    thread_local! { pub(super) static READS: Cell<usize> = const { Cell::new(0) }; }

    fn utc_date(second: i64) -> Start {
        Start::new(
            CivilDateTime::from_unix_seconds(second).expect("date"),
            TimeDomain::Utc,
        )
    }

    fn full_block() -> DateTree {
        let mut tree = DateTree::default();
        for i in 0..BLOCK {
            tree.insert(utc_date(2 * i64::try_from(i).expect("index")), usize::MAX)
                .expect("fill");
        }
        tree
    }

    #[test]
    fn extending_either_edge_preserves_packed_blocks_without_a_tree_search() {
        let full = full_block();
        assert_eq!(full.nodes.capacity(), 1);
        for second in [-1, 300] {
            let mut tree = full.clone();
            let original = tree.root;
            READS.set(0);
            tree.insert(utc_date(second), usize::MAX).expect("extend");
            assert_eq!(READS.get(), 0);
            assert_eq!(tree.root, original, "one child needs no rotation");
            assert_eq!(tree.nodes[0].values.len(), BLOCK);
            assert_eq!(tree.nodes[1].values, [utc_date(second)]);
            assert_balanced(&tree);
        }
        let mut tree = full;
        tree.nodes.reserve_exact(3);
        let capacity = tree.nodes.capacity();
        for second in BLOCK..=3 * BLOCK {
            tree.insert(
                utc_date(2 * i64::try_from(second).expect("index")),
                usize::MAX,
            )
            .expect("append");
        }
        assert_eq!(tree.nodes.len(), 4);
        assert_eq!(tree.nodes.capacity(), capacity, "reuse the last free slot");
        let last = tree.begin(tree.last);
        READS.set(0);
        assert_eq!(tree.after(Timestamp(last.unix_seconds())).next(), None);
        assert_eq!(READS.get(), 1, "the last block is directly addressable");
    }

    #[test]
    fn filling_an_interior_gap_splits_the_predecessor_and_rotates_right_then_left() {
        let mut tree = full_block();
        tree.insert(utc_date(300), usize::MAX)
            .expect("new last block");
        tree.insert(utc_date(255), usize::MAX)
            .expect("interior split");
        assert_balanced(&tree);
        let root = tree.root.expect("root");
        assert_eq!(tree.nodes[tree.first].values.len(), BLOCK / 2);
        assert_eq!(tree.nodes[root].values.len(), BLOCK / 2 + 1);
        assert_eq!(tree.end(root), utc_date(255).local);
        assert!(tree.contains_local(utc_date(255).local));
        assert!(!tree.contains_local(utc_date(256).local));
    }

    #[test]
    fn equal_readings_at_the_cut_or_right_edge_stay_in_the_same_block() {
        for second in [126, 254] {
            let mut tree = full_block();
            let extra = Start::new(utc_date(second).local, TimeDomain::Floating);
            tree.insert(extra, BLOCK + 1).expect("split");
            assert_balanced(&tree);
            tree.insert(extra, BLOCK + 1)
                .expect("duplicate at capacity");
        }

        let mut tree = DateTree::default();
        for second in 0..127 {
            let date = utc_date(second);
            tree.insert(date, BLOCK).expect("fill");
            if second == 63 {
                tree.insert(Start::new(date.local, TimeDomain::Floating), BLOCK)
                    .expect("pair across split");
            }
        }
        // Split just after the pair, not before or past it.
        tree.insert(Start::new(utc_date(64).local, TimeDomain::Zoned), BLOCK + 1)
            .expect("split");
        assert_balanced(&tree);
        assert_eq!(tree.begin(tree.last), utc_date(64).local);
    }

    #[test]
    fn only_unbudgeted_utc_windows_seek_date_indexes() {
        use crate::rrule::{AllocRecurrenceSet, SetLimits, WorkBudget};
        for (suffix, budgeted) in [("Z", true), ("", false)] {
            let text = format!("DTSTART:19700101T000000{suffix}\nRDATE:19700101T000005{suffix}");
            let set = AllocRecurrenceSet::parse(&text, None, SetLimits { rules: 0, dates: 1 })
                .expect("dates");
            let budget = WorkBudget::new(100);
            READS.set(0);
            let mut window = if budgeted {
                set.between_with_work_budget(Timestamp(2).., 1, &Utc, &budget)
            } else {
                set.between(Timestamp(2).., 1, &Utc)
            }
            .expect("window");
            assert_eq!(READS.get(), 0, "the resolving merge scans dates lazily");
            assert_eq!(
                window.next().expect("RDATE").expect("UTC").instant,
                Timestamp(5)
            );
        }
    }

    #[test]
    fn single_result_reads_only_the_first_later_inclusion() {
        use crate::rrule::{AllocRecurrenceSet, SetLimits};
        let set = AllocRecurrenceSet::parse(
            "DTSTART:19700101T000000Z\nRRULE:FREQ=DAILY\nRDATE:19700101T000005Z,19700101T000006Z",
            None,
            SetLimits { rules: 1, dates: 2 },
        )
        .expect("set");
        READS.set(0);
        let next = set
            .next_after(Timestamp(0), &Utc)
            .expect("query")
            .expect("date");
        assert_eq!(next.instant, Timestamp(5));
        assert_eq!(READS.get(), 2, "one block search and one value");
    }

    #[test]
    fn date_only_queries_do_not_restart_the_merge_after_an_exclusion() {
        use crate::rrule::{AllocRecurrenceSet, SetLimits};
        let set = AllocRecurrenceSet::parse(
            "DTSTART:19700101T000000Z\nRDATE:19700101T000005Z,19700101T000006Z\n\
             EXDATE:19700101T000005Z",
            None,
            SetLimits { rules: 0, dates: 2 },
        )
        .expect("dates");
        READS.set(0);
        let next = set
            .next_after(Timestamp(0), &Utc)
            .expect("query")
            .expect("date");
        assert_eq!(next.instant, Timestamp(6));
        assert_eq!(READS.get(), 5, "two block searches and three values");
    }

    #[test]
    fn splitting_a_block_keeps_equal_readings_stable_and_searchable() {
        let value =
            |s, domain| Start::new(CivilDateTime::from_unix_seconds(s).expect("date"), domain);
        let mut tree = DateTree::default();
        let mut expected = Vec::new();
        let midpoint = i64::try_from(BLOCK / 2).expect("block size") - 1;
        for i in 0..BLOCK - 2 {
            let second = i64::try_from(i).expect("second");
            expected.push(value(second, TimeDomain::Utc));
            if second == midpoint {
                expected.push(value(second, TimeDomain::Zoned));
                expected.push(value(second, TimeDomain::Floating));
            }
        }
        for &date in &expected {
            tree.insert(date, BLOCK + 1).expect("fill");
        }
        let extra = value(1, TimeDomain::Floating);
        tree.insert(extra, BLOCK + 1).expect("split");
        expected.insert(2, extra);
        for &date in &expected {
            tree.insert(date, BLOCK + 1).expect("duplicate");
        }
        assert_balanced(&tree);
        assert_eq!(tree.iter().collect::<Vec<_>>(), expected);
        for after in [
            i64::MIN,
            -1,
            midpoint - 1,
            midpoint,
            midpoint + 1,
            200,
            i64::MAX,
        ] {
            assert!(
                tree.after(Timestamp(after)).eq(expected
                    .iter()
                    .copied()
                    .filter(|d| d.local.unix_seconds() > after))
            );
        }
    }

    #[test]
    fn late_utc_windows_skip_the_prefix_of_both_trees() {
        use crate::rrule::{AllocRecurrenceSet, SetLimits};
        let start = Start::new(
            CivilDateTime::from_unix_seconds(0).expect("epoch"),
            TimeDomain::Utc,
        );
        let mut set = AllocRecurrenceSet::new(
            start,
            SetLimits {
                rules: 0,
                dates: 32_768,
            },
        )
        .expect("set");
        for i in 0..32_768 {
            let step = 1 + (i * 7919) % 32_768;
            let date = Start::new(
                CivilDateTime::from_unix_seconds(step).expect("date"),
                TimeDomain::Utc,
            );
            set.add_rdate_value(date).expect("date");
            if step % 2 == 0 {
                set.add_exdate_value(date).expect("exdate");
            }
        }
        READS.set(0);
        let actual = set
            .between(Timestamp(32_763)..=Timestamp(32_766), 12, &Utc)
            .expect("window")
            .map(|v| v.expect("value").instant.0)
            .collect::<Vec<_>>();
        assert_eq!(actual, [32_763, 32_765]);
        assert_eq!(
            set.next_after(Timestamp(32_765), &Utc)
                .expect("query")
                .expect("value")
                .instant,
            Timestamp(32_767)
        );
        assert!(READS.get() < 128, "read {} dates and blocks", READS.get());
    }

    #[test]
    fn full_stream_date_visits() {
        use crate::rrule::{AllocRecurrenceSet, SetLimits};
        let start = Start::new(
            CivilDateTime::from_unix_seconds(0).expect("epoch"),
            TimeDomain::Utc,
        );
        for size in [10, 1000, 10_000] {
            for reverse in [false, true] {
                for mode in ["utc", "alternating", "mixed"] {
                    if mode == "mixed" && size > 10 && cfg!(debug_assertions) {
                        continue;
                    }
                    let mut set = AllocRecurrenceSet::new(
                        start,
                        SetLimits {
                            rules: 0,
                            dates: size,
                        },
                    )
                    .expect("set");
                    for i in 0..size {
                        let step = if reverse { size - i } else { i + 1 };
                        let local =
                            CivilDateTime::from_unix_seconds(i64::try_from(step).expect("step"))
                                .expect("date");
                        let domain = if mode == "mixed" && step == size {
                            TimeDomain::Zoned
                        } else {
                            TimeDomain::Utc
                        };
                        let date = Start::new(local, domain);
                        set.add_rdate_value(date).expect("include");
                        if mode == "alternating" && step % 2 == 0 {
                            set.add_exdate_value(date).expect("exclude");
                        }
                    }
                    READS.set(0);
                    let count = set.cursor(&Utc).expect("cursor").fold(0, |count, item| {
                        item.expect("date");
                        count + 1
                    });
                    let visits = READS.get();
                    println!(
                        "size={size} reverse={reverse} {mode}: {visits} visits / {count} results"
                    );
                    assert_eq!(
                        count,
                        1 + if mode == "alternating" {
                            size / 2
                        } else {
                            size
                        }
                    );
                    if mode != "mixed" {
                        assert_eq!(
                            visits,
                            size + if mode == "alternating" { size / 2 } else { 0 }
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn insertion_stops_scanning_after_the_equal_local_group_and_uses_available_capacity() {
        let local = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("start");
        let mut tree = DateTree::default();
        for second in 0..4 {
            tree.insert(
                Start::new(
                    local.checked_add_seconds(second).expect("date"),
                    TimeDomain::Utc,
                ),
                4,
            )
            .expect("insert");
        }
        assert_eq!(
            tree.nodes[0].values.capacity(),
            4,
            "one available slot requires no extra reservation"
        );
        for second in 4..128 {
            tree.insert(
                Start::new(
                    local.checked_add_seconds(second).expect("date"),
                    TimeDomain::Utc,
                ),
                129,
            )
            .expect("insert");
        }
        READS.set(0);
        tree.insert(Start::new(local, TimeDomain::Floating), 129)
            .expect("equal local group");
        assert!(
            (1..=30).contains(&READS.get()),
            "insertion scanned unrelated values: {}",
            READS.get()
        );
        assert_balanced(&tree);
    }

    #[test]
    fn balanced_insertion_is_logarithmic_and_preserves_sorted_stable_values() {
        let local = CivilDateTime::new(2024, 1, 1, 0, 0, 0).expect("date");
        for size in [10_usize, 1000, 10000] {
            let mut reference = DateTree::default();
            for order in [0, 1, 2] {
                let mut indices: Vec<_> = (0..size).collect();
                if order == 1 {
                    indices.reverse();
                }
                if order == 2 {
                    for index in (1..size).rev() {
                        indices.swap(index, (index * 7919 + 23) % (index + 1));
                    }
                }
                let mut tree = DateTree::default();
                READS.set(0);
                for index in indices {
                    let value = Start::new(
                        local
                            .checked_add_seconds(i64::try_from(index).expect("index"))
                            .expect("date"),
                        TimeDomain::Utc,
                    );
                    tree.insert(value, size).expect("insertion");
                    let root = tree.root.expect("nonempty tree");
                    assert!(tree.nodes[root].parent.is_none());
                    for child in tree.nodes[root]
                        .left
                        .into_iter()
                        .chain(tree.nodes[root].right)
                    {
                        assert_ne!(child, root);
                        assert_eq!(tree.nodes[child].parent, Some(root));
                    }
                }
                assert_balanced(&tree);
                let logarithm = usize::try_from(size.ilog2() + 1).expect("logarithm");
                assert!(READS.get() <= 5 * size * logarithm);
                assert!(usize::from(tree.height(tree.root)) <= 2 * logarithm);
                let actual: Vec<_> = tree
                    .iter()
                    .map(|v| v.local.unix_seconds() - local.unix_seconds())
                    .collect();
                let expected: Vec<_> = (0..i64::try_from(size).expect("size")).collect();
                assert_eq!(actual, expected);
                if order == 0 {
                    reference = tree.clone();
                }
                assert_eq!(tree, reference);
                let hash = |value: &DateTree| {
                    let mut hash = DefaultHasher::new();
                    value.hash(&mut hash);
                    hash.finish()
                };
                assert_eq!(hash(&tree), hash(&reference));
                assert_ne!(hash(&tree), hash(&DateTree::default()));
                assert!(format!("{tree:?}").contains("2024"));
                let duplicate = Start::new(local, TimeDomain::Utc);
                tree.insert(duplicate, size).expect("duplicate at capacity");
                assert_eq!(tree, reference);
                assert_eq!(
                    tree.insert(Start::new(local, TimeDomain::Floating), size),
                    Err(Error::Capacity)
                );
                assert_eq!(tree, reference);
            }
        }
        let mut tree = DateTree::default();
        for domain in [TimeDomain::Zoned, TimeDomain::Utc, TimeDomain::Floating] {
            tree.insert(Start::new(local, domain), 4).expect("domain");
        }
        assert_eq!(
            tree.iter().map(|value| value.domain).collect::<Vec<_>>(),
            [TimeDomain::Zoned, TimeDomain::Utc, TimeDomain::Floating]
        );
    }

    fn assert_balanced(tree: &DateTree) {
        assert_eq!(
            tree.len,
            tree.nodes.iter().map(|n| n.values.len()).sum::<usize>()
        );
        for (index, node) in tree.nodes.iter().enumerate() {
            assert!((1..=BLOCK).contains(&node.values.len()));
            assert!(node.values.is_sorted_by_key(|v| v.local));
            if let Some(next) = tree.successor(index) {
                assert!(tree.end(index) < tree.begin(next));
            }
            let left = tree.height(node.left);
            let right = tree.height(node.right);
            assert_eq!(node.height, 1 + left.max(right));
            assert!(left.abs_diff(right) <= 1);
            for child in node.left.into_iter().chain(node.right) {
                assert_ne!(child, index);
                assert_eq!(tree.nodes[child].parent, Some(index));
                assert!(tree.nodes[child].height < node.height);
            }
        }
    }
}
