//! Position filters select arithmetic progressions in the logical result,
//! including duplicates. Compose them before enumerating the requested nodes.
use super::{PseudoClass, PseudoName, parse_nth_match_formula};

#[derive(Clone, Copy)]
pub(super) struct Positions {
    first: u64,
    step: u64,
    count: u64,
}

impl Positions {
    pub(super) fn select(total: u64, filters: &[PseudoClass]) -> Self {
        let mut result = Self {
            first: 0,
            step: 1,
            count: total,
        };
        for filter in filters {
            if result.count == 0 {
                break;
            }
            match filter.name {
                PseudoName::First => result.count = 1,
                PseudoName::Last => {
                    result.first = result.last();
                    result.count = 1;
                }
                PseudoName::NthMatch => {
                    let Some((a, b)) = filter.arg_raw.as_deref().and_then(parse_nth_match_formula)
                    else {
                        result.count = 0;
                        break;
                    };
                    result.nth(a, b);
                }
                _ => continue,
            }
        }
        result
    }

    fn last(self) -> u64 {
        self.first + (self.count - 1) * self.step
    }

    fn nth(&mut self, a: i32, b: i32) {
        // an+b is one-based, n >= 0. Negative a bounds the last position,
        // but the selected nodes are still emitted in their original order.
        let offset = i64::from(b) - 1;
        let step = i64::from(a).abs().max(1);
        let start = if a == 0 || (a > 0 && offset >= 0) {
            offset
        } else {
            offset.rem_euclid(step)
        };
        let end = if a > 0 {
            self.count
        } else {
            self.count.min(b.max(0) as u64)
        };
        if start < 0 || start as u64 >= end {
            self.count = 0;
            return;
        }
        let start = start as u64;
        self.first += self.step * start;
        self.count = (end - start).div_ceil(step as u64);
        // A composed step can exceed u64 only after the set is a singleton.
        if self.count > 1 {
            self.step *= step as u64;
        }
    }

    /// Local half-open slice and stride within a segment of the logical result.
    pub(super) fn segment(self, base: u64, len: usize) -> Option<(usize, usize, usize)> {
        let skip = base.saturating_sub(self.first).div_ceil(self.step);
        if skip >= self.count {
            return None;
        }
        let start = self.first + skip * self.step - base;
        if start >= len as u64 {
            return None;
        }
        let end = (self.last() + 1 - base).min(len as u64);
        // On 32-bit targets an enormous stride still selects the first item.
        let stride = usize::try_from(self.step).unwrap_or(usize::MAX);
        Some((start as usize, end as usize, stride))
    }
}
