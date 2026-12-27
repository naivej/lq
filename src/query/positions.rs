//! Position filters select arithmetic progressions in the logical result,
//! including duplicates. Compose them before enumerating the requested nodes.
use super::{PseudoClass, PseudoName, QueryError, err, parse_nth_match_formula};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Positions {
    pub(super) first: u128,
    step: u128,
    pub(super) count: u128,
}

impl Positions {
    pub(super) fn select(total: u128, filters: &[PseudoClass]) -> Result<Self, QueryError> {
        // At saturation we have an exact prefix. A finite upper bound
        // inside it makes all later filters exact again.
        let mut bounded = total != u128::MAX;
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
                PseudoName::First => {
                    bounded = true;
                    result.count = 1;
                }
                PseudoName::Last if !bounded => break,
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
                    bounded |= a <= 0 && result.count >= b.max(0) as u128;
                    result.nth(a, b);
                }
                _ => continue,
            }
        }
        if !bounded {
            return Err(err(
                "Too many overlapping matches to count. Narrow the selector before :nth-match().",
            ));
        }
        Ok(result)
    }

    /// A prefix of the input yields a prefix of the selected positions
    /// until the first :last. A known upper bound therefore suffices for
    /// every forward filter. After :last at most one candidate remains.
    pub(super) fn collect<T>(
        mut matches: impl DoubleEndedIterator<Item = T>,
        upper: usize,
        filters: &[PseudoClass],
    ) -> Result<Vec<T>, QueryError> {
        let Some(first) = filters.iter().position(super::is_ordinal) else {
            return Ok(matches.collect());
        };
        let last = filters.iter().position(|p| p.name == PseudoName::Last);
        if let Some(at) = last {
            if Self::select(1, &filters[at + 1..])?.count == 0 {
                return Ok(Vec::new());
            }
            if first == at {
                return Ok(matches.next_back().into_iter().collect());
            }
        }
        let positions = Self::select(upper as u128, &filters[..last.unwrap_or(filters.len())])?;
        let selected = matches
            .skip(positions.first as usize)
            .step_by(usize::try_from(positions.step).unwrap_or(usize::MAX))
            .take(positions.count as usize);
        Ok(if last.is_some() {
            selected.last().into_iter().collect()
        } else {
            selected.collect()
        })
    }

    fn last(self) -> u128 {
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
            self.count.min(b.max(0) as u128)
        };
        if start < 0 || start as u128 >= end {
            self.count = 0;
            return;
        }
        let start = start as u128;
        self.first += self.step * start;
        self.count = (end - start).div_ceil(step as u128);
        // A composed step can exceed u128 only after the set is a singleton.
        if self.count > 1 {
            self.step *= step as u128;
        }
    }

    /// A run of distinct nodes fits in a slice even when the logical
    /// stride came from the composition of several very large steps.
    pub(super) fn indices(self, range: std::ops::Range<usize>) -> impl Iterator<Item = usize> {
        let start = range.start + self.first as usize;
        let stride = usize::try_from(self.step).unwrap_or(usize::MAX);
        (start..range.end).step_by(stride).take(self.count as usize)
    }

    /// Restrict this progression to a single branch and rebase it to
    /// that branch. Two visits with the same local selection can share it.
    pub(super) fn within(self, base: u128, len: u128) -> Option<Self> {
        let skip = base.saturating_sub(self.first).div_ceil(self.step);
        if skip >= self.count {
            return None;
        }
        let first = self.first + skip * self.step - base;
        if first >= len {
            return None;
        }
        let count = (self.count - skip).min((len - first).div_ceil(self.step));
        Some(Self {
            first,
            count,
            step: if count == 1 { 1 } else { self.step },
        })
    }
}
