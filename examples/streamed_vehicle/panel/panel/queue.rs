//! Queue policy for one known pair. A render submission may drain the
//! original vertex copy while we are decoding its matching index block.
//! Recheck both live allocations before changing either queued source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Plan {
    Swap(usize),
    Append,
}
#[derive(Clone, Copy)]
pub(crate) struct Live {
    pub generation: u64,
    pub size: usize,
    pub updated: bool,
}
impl Live {
    pub fn matches(self, generation: u64, expected: usize) -> bool {
        !self.updated
            && self.generation == generation
            && generation != 0
            && expected == self.size
            && expected != 0
    }
}
pub(crate) fn plan(
    current: Live,
    generation: u64,
    offset: u64,
    size: usize,
    pending: impl Iterator<Item = (usize, u64, u64)>,
    space: u64,
) -> Option<Plan> {
    if !current.matches(generation, size) {
        return None;
    }
    let len = u64::try_from(size).ok()?;
    let end = offset.checked_add(len)?;
    for (which, at, n) in pending {
        if at < end && at.checked_add(n)? > offset {
            return (at == offset && n == len).then_some(Plan::Swap(which));
        }
    }
    // The first submission was already taken. Initial indices are
    // still pending, so put a full replacement ahead of them.
    (len <= space).then_some(Plan::Append)
}
#[cfg(test)]
mod tests {
    use super::*;
    const LIVE: Live = Live {
        generation: 17,
        size: 80,
        updated: false,
    };
    #[test]
    fn split_batch_needs_room_for_exactly_one_copy() {
        assert_eq!(
            plan(
                LIVE,
                17,
                100,
                80,
                [(1, 0, 100), (2, 180, 150)].into_iter(),
                80
            ),
            Some(Plan::Append)
        );
        assert_eq!(plan(LIVE, 17, 100, 80, std::iter::empty(), 79), None);
        assert_eq!(
            plan(LIVE, 17, 100, 80, [(11, 100, 80)].into_iter(), 0),
            Some(Plan::Swap(11))
        );
    }
    #[test]
    fn a_changed_producer_or_intervening_copy_declines_the_pair() {
        for x in [
            Live {
                updated: true,
                ..LIVE
            },
            Live { size: 79, ..LIVE },
            Live {
                generation: 22,
                ..LIVE
            },
        ] {
            assert_eq!(plan(x, 17, 100, 80, std::iter::empty(), 100), None);
            assert_eq!(plan(x, 17, 100, 80, [(11, 100, 80)].into_iter(), 100), None);
        }
        for (at, n) in [(98, 3), (110, 4), (179, 2), (100, u64::MAX)] {
            assert_eq!(
                plan(
                    LIVE,
                    17,
                    100,
                    80,
                    [(7, at, n), (6, 100, 80)].into_iter(),
                    100
                ),
                None
            );
        }
        assert_eq!(
            plan(LIVE, 17, u64::MAX - 2, 80, std::iter::empty(), 100),
            None
        );
    }
}
