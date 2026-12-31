use ::core::{fmt, iter};

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub(super) struct Field {
    pub(super) bits: u64,
    pub(super) wildcard: bool,
}

impl Field {
    pub(super) fn previous(self, value: u8) -> Option<u8> {
        let bits = self.bits & (u64::MAX >> (63 - value.min(63)));
        (bits != 0).then(|| u8::try_from(bits.ilog2()).unwrap_or_default())
    }
    pub(super) const fn single(value: u8) -> Self {
        Self {
            bits: 1 << value,
            wildcard: false,
        }
    }

    pub(super) const fn contains(self, value: u8) -> bool {
        self.bits & (1 << value) != 0
    }

    // #[gamma::skip(parameter.default_shadow, tag = "timeout", reason = "Recorded timeout when field advancement repeatedly restarts at zero.")]
    pub(super) fn next(self, value: u8) -> Option<u8> {
        // #[gamma::skip(bitwise.and_to_or, shift.shl_to_shr, tag = "timeout", reason = "Recorded timeout when successor lookup returns already-consumed field values.")]
        let bits = self.bits & (u64::MAX << value);
        if bits == 0 {
            // #[gamma::skip(option.none_to_some, tag = "timeout", reason = "Recorded timeout when exhausted fields continue returning zero.")]
            None
        } else {
            u8::try_from(bits.trailing_zeros()).ok()
        }
    }
}

pub(super) fn separator(f: &mut fmt::Formatter<'_>, first: &mut bool) -> fmt::Result {
    if !*first {
        f.write_str(",")?;
    }
    // #[gamma::skip(assign_value.default, tag = "equivalent", reason = "The default value of bool is exactly false.")]
    *first = false;
    Ok(())
}

pub(super) fn bit_values(mut bits: u64) -> impl Iterator<Item = u32> {
    iter::from_fn(move || {
        (bits != 0).then(|| {
            let value = bits.trailing_zeros();
            // #[gamma::skip(arith.sub_to_add, arith.sub_to_div, assign.and_to_or, literal.int_decrement, stmt.delete_assign, tag = "outofmem", reason = "Runaway bit iteration exceeded the measured 512 MiB test limit.")]
            bits &= bits - 1;
            value
        })
    })
}

pub(super) fn display_field(
    f: &mut fmt::Formatter<'_>,
    field: Field,
    min: u8,
    max: u8,
    shift: u8,
    first: &mut bool,
) -> fmt::Result {
    let full = ((1_u64 << (max + 1)) - 1) & (u64::MAX << min);
    if field.bits == full && field.wildcard {
        // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "Wildcard field separators are first, so this call writes nothing and cannot fail.")]
        separator(f, first)?;
        return f.write_str("*");
    }
    let mut bits = field.bits;
    if field.wildcard {
        // #[gamma::skip(try.propagate_to_unwrap, tag = "equivalent", reason = "Wildcard field separators are first, so this call writes nothing and cannot fail.")]
        separator(f, first)?;
        write!(f, "*/{}", max - min + 1)?;
        bits &= !(1 << min);
    }
    for value in bit_values(bits & full) {
        separator(f, first)?;
        write!(f, "{}", value + u32::from(shift))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Field;

    #[test]
    fn field_successors_and_predecessors_match_a_linear_bit_oracle() {
        for bits in [
            0,
            1,
            1 << 63,
            u64::MAX,
            0x8000_0000_0000_0081,
            0x5555_aaaa_5555_aaaa,
        ] {
            let field = Field {
                bits,
                wildcard: false,
            };
            for value in 0..=u8::MAX {
                let expected = (0_u8..64)
                    .rev()
                    .find(|&bit| bit <= value && bits & (1 << bit) != 0);
                assert_eq!(field.previous(value), expected, "{bits:x}, {value}");
                if value < 64 {
                    let expected = (value..64).find(|&bit| bits & (1 << bit) != 0);
                    assert_eq!(field.next(value), expected, "{bits:x}, {value}");
                }
            }
        }
    }
}
