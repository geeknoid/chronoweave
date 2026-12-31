//! Fold detection across vector and slice boundaries.
use chronoweaver_simd::find_fold;

#[test]
fn long_spans_keep_the_first_fold_across_vector_boundaries() {
    let mut bytes = [b'x'; 224];
    for i in 16..=208 {
        bytes[i..i + 3].copy_from_slice(b"\r\n ");
        assert_eq!(find_fold(&bytes), Some(i));
        bytes[i..i + 3].fill(b'x');
    }
    assert_eq!(find_fold(&bytes), None);
}

#[test]
fn unaligned_search_matches_scalar_at_every_block_and_tail_position() {
    for offset in 0..16 {
        for len in 0..=49 {
            for pattern in [b"\r\n ", b"\r\n\t", b"\r\nX", b"\r\r\n"] {
                let mut bytes = [b'x'; 68];
                let slice = &mut bytes[offset..offset + len];
                for i in 0..len {
                    let n = (len - i).min(pattern.len());
                    slice[i..i + n].copy_from_slice(&pattern[..n]);
                    let expected = slice
                        .windows(3)
                        .position(|w| w == b"\r\n " || w == b"\r\n\t");
                    assert_eq!(find_fold(slice), expected);
                    slice[i..i + n].fill(b'x');
                }
                assert_eq!(find_fold(slice), None);
            }
        }
    }
    assert_eq!(find_fold(b"\r\nx\r\n \r\n\t1234567890"), Some(3));
}
