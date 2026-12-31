//! Search RFC 5545 input without reading beyond the supplied slice.
//! `wide` selects vector operations at compile time for supported targets
//! and uses portable operations elsewhere.
#![no_std]
#![forbid(unsafe_code)]

mod fold;

pub use fold::find_fold;
