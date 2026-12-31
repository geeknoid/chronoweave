use super::Start;
use alloc::vec::Vec;

#[derive(Clone, Debug)]
pub(super) struct DateNode {
    pub(super) first_key: u64,
    pub(super) values: Vec<Start>,
    pub(super) left: Option<usize>,
    pub(super) right: Option<usize>,
    pub(super) parent: Option<usize>,
    pub(super) height: u8,
}
