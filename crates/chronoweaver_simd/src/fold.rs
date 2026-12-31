use wide::u8x16;

/// Find the first CRLF followed by a space or tab, including across block boundaries.
#[must_use]
#[expect(
    clippy::inline_always,
    reason = "Keep the first-vector check in the caller's unfolding loop; longer searches go through scan."
)]
#[inline(always)]
pub fn find_fold(input: &[u8]) -> Option<usize> {
    let Some(head) = input.first_chunk::<18>() else {
        return short_tail(input);
    };
    // Two lookahead bytes cover a fold starting even in the last lane.
    // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "The enclosing slice length check guarantees this chunk exists.")]
    let offset = first_lane(carriage_returns(*head.first_chunk::<16>()?));
    if
    // #[gamma::skip(literal.int_increment, relational.lt_to_le, tag = "equivalent", reason = "The lane is 0..15 or the no-hit sentinel, which is at least 32.")]
    offset < 16 {
        if head[offset + 1] == b'\n' && matches!(head[offset + 2], b' ' | b'\t') {
            return Some(offset);
        }
        // #[gamma::skip(arith.add_to_mul, expr.decrement, literal.int_decrement, tag = "equivalent", reason = "Scanning earlier only rechecks bytes already known not to start a fold.")]
        return scan(input, offset + 1);
    }
    // #[gamma::skip(literal.int_decrement, literal.int_to_one, literal.int_to_zero, tag = "equivalent", reason = "The first 16 bytes have no CR, so moving the probe earlier falls through to the scan at 16.")]
    let rest = &input[16..];
    if
    // #[gamma::skip(cond.always_false, literal.int_increment, tag = "equivalent", reason = "Skipping this shortcut leaves the CR check to scan; byte one cannot be both CR and LF.")]
    rest[0] == b'\r' {
        if matches!(&rest[1..], [b'\n', b' ' | b'\t', ..]) {
            return Some(16);
        }
        // #[gamma::skip(literal.int_decrement, literal.int_to_one, literal.int_to_zero, tag = "equivalent", reason = "Scanning earlier only rechecks bytes already known not to start a fold.")]
        return scan(input, 17);
    }
    // #[gamma::skip(literal.int_decrement, literal.int_to_one, literal.int_to_zero, tag = "equivalent", reason = "Shortening the covered tail falls back to the full scan.")]
    let two_vectors = 32;
    if
    // #[gamma::skip(cond.always_false, literal.int_increment, range.inclusive_to_exclusive, tag = "equivalent", reason = "Narrowing two-vector rejection falls back to scanning the same tail.")]
    (16..=two_vectors).contains(&rest.len()) {
        // The second and last vectors together cover the entire tail.
        // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "The enclosing slice length check guarantees this chunk exists.")]
        let hits = carriage_returns(*rest.first_chunk::<16>()?)
            // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "The enclosing slice length check guarantees this chunk exists.")]
            | carriage_returns(*rest.last_chunk::<16>()?);
        // #[gamma::skip(call.replace_with_default, call_result.default, cond.always_false, literal.int_increment, relational.ge_to_gt, tag = "equivalent", reason = "The no-hit lane is at least 32; bypassing rejection falls back to an exact search.")]
        if first_lane(hits) >= 16 {
            return None;
        }
    }
    // #[gamma::skip(literal.int_decrement, literal.int_increment, literal.int_to_one, literal.int_to_zero, tag = "equivalent", reason = "Bytes through index 16 were checked for CR; rechecking or skipping them changes no fold.")]
    scan(input, 16)
}

#[inline(never)]
fn short_tail(input: &[u8]) -> Option<usize> {
    // #[gamma::skip(cond.always_false, literal.int_decrement, literal.int_to_one, literal.int_to_zero, relational.le_to_lt, tag = "equivalent", reason = "The scalar search recognizes the same short folds.")]
    if input.len() <= 3 {
        return matches!(input, b"\r\n " | b"\r\n\t").then_some(0);
    }
    if let Some(block) = input.first_chunk::<16>() {
        // #[gamma::skip(call.replace_with_default, call_result.default, cond.always_false, literal.int_decrement, literal.int_increment, relational.ge_to_gt, tag = "equivalent", reason = "Lane 15 cannot start a fold in a tail shorter than 18 bytes; bypassing rejection uses scalar search.")]
        if first_lane(carriage_returns(*block)) >= 16 {
            return None;
        }
    } else if let Some(block) = input.first_chunk::<8>() {
        let first = u64::from_ne_bytes(*block);
        // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "The enclosing slice length check guarantees this chunk exists.")]
        let last = u64::from_ne_bytes(*input.last_chunk::<8>()?);
        // #[gamma::skip(cond.always_false, tag = "equivalent", reason = "The scalar search recognizes the same short folds.")]
        if !contains_cr(first) && !contains_cr(last) {
            return None;
        }
    }
    scalar(input)
}

#[inline]
fn contains_cr(word: u64) -> bool {
    let x = word ^ 0x0d0d_0d0d_0d0d_0d0d;
    x.wrapping_sub(0x0101_0101_0101_0101) & !x & 0x8080_8080_8080_8080 != 0
}

#[inline]
fn carriage_returns(block: [u8; 16]) -> u8x16 {
    u8x16::new(block).cmp_eq(u8x16::splat(b'\r'))
}

#[cfg(target_arch = "aarch64")]
#[inline]
fn first_lane(hits: u8x16) -> usize {
    // NEON can find the first matching lane with a horizontal min.
    let lanes = u8x16::new([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]);
    usize::from(
        (lanes | !hits)
            .to_array()
            .into_iter()
            .min()
            // #[gamma::skip(expr.decrement, tag = "equivalent", reason = "The lane array always has sixteen elements.")]
            .unwrap_or(u8::MAX),
    )
}

#[cfg(not(target_arch = "aarch64"))]
#[inline]
fn first_lane(hits: u8x16) -> usize {
    hits.move_mask().trailing_zeros() as usize
}

#[inline(never)]
fn scan(input: &[u8], mut index: usize) -> Option<usize> {
    while let Some(block) = input[index..].first_chunk::<16>() {
        let lane = first_lane(carriage_returns(*block));
        if
        // #[gamma::skip(literal.int_increment, relational.lt_to_le, tag = "equivalent", reason = "The lane is 0..15 or the no-hit sentinel, which is at least 32.")]
        lane < 16 {
            // #[gamma::skip(arith.add_to_mul, arith.add_to_sub, tag = "timeout", reason = "The vector scan timed out revisiting the same bytes.")]
            let offset = index + lane;
            if matches!(input.get(offset + 1..offset + 3), Some(b"\n " | b"\n\t")) {
                return Some(offset);
            }
            // #[gamma::skip(arith.add_to_mul, assign_value.default, literal.int_decrement, stmt.delete_assign, tag = "timeout", reason = "The vector scan timed out revisiting the same bytes.")]
            index = offset + 1;
            // #[gamma::skip(loop.continue_to_break, tag = "equivalent", reason = "An earlier scalar or overlapping scan searches the same remaining bytes.")]
            continue;
        }
        // #[gamma::skip(literal.int_decrement, literal.int_to_one, tag = "equivalent", reason = "An earlier scalar or overlapping scan searches the same remaining bytes.")]
        // #[gamma::skip(literal.int_to_zero, stmt.delete_assign, tag = "timeout", reason = "The vector scan timed out revisiting the same bytes.")]
        index += 16;
        while let Some([a, b, c, d]) = input[index..].as_chunks::<16>().0.first_chunk::<4>() {
            // #[gamma::skip(cond.always_true, tag = "equivalent", reason = "An earlier scalar or overlapping scan searches the same remaining bytes.")]
            if (carriage_returns(*a)
                | carriage_returns(*b)
                | carriage_returns(*c)
                | carriage_returns(*d))
            .any()
            {
                // #[gamma::skip(loop.break_to_continue, tag = "timeout", reason = "The vector scan timed out revisiting the same bytes.")]
                break;
            }
            // #[gamma::skip(literal.int_decrement, literal.int_to_one, tag = "equivalent", reason = "An earlier scalar or overlapping scan searches the same remaining bytes.")]
            // #[gamma::skip(literal.int_to_zero, stmt.delete_assign, tag = "timeout", reason = "The vector scan timed out revisiting the same bytes.")]
            index += 64;
        }
    }
    scalar(&input[index..]).map(|i| index + i)
}

#[inline]
fn scalar(input: &[u8]) -> Option<usize> {
    input
        .windows(3)
        .position(|w| matches!(w, b"\r\n " | b"\r\n\t"))
}

#[cfg(test)]
mod tests {
    use super::{carriage_returns, contains_cr, find_fold, first_lane, scan};

    #[test]
    fn vector_and_word_probes_distinguish_every_lane_from_near_misses() {
        let mut block = [b'x'; 16];
        assert!(first_lane(carriage_returns(block)) >= 16);
        for lane in (0..16).rev() {
            block[lane] = b'\r';
            assert_eq!(first_lane(carriage_returns(block)), lane);
        }
        for byte in 0..=u8::MAX {
            let mut word = [b'x'; 8];
            for lane in 0..8 {
                word[lane] = byte;
                assert_eq!(contains_cr(u64::from_le_bytes(word)), byte == b'\r');
                word[lane] = b'x';
            }
        }
    }

    #[test]
    fn false_prefixes_do_not_hide_adjacent_folds_or_match_bare_line_feeds() {
        for index in [0, 1, 15, 16, 17, 32] {
            let mut input = [b'x'; 49];
            for byte in [b'x', 0, b'\r'] {
                input[index..index + 3].copy_from_slice(&[byte, b'\n', b' ']);
                assert_eq!(find_fold(&input), (byte == b'\r').then_some(index));
            }
            input[index..index + 4].copy_from_slice(b"\r\r\n\t");
            assert_eq!(find_fold(&input), Some(index + 1));
        }
        assert_eq!(find_fold(b"\rx 0123456789012345"), None);
        assert_eq!(scan(b"\r\n x\n 0123456789012345\r\n ", 3), Some(22));
    }
}
