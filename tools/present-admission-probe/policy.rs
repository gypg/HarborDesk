// Diagnostic only: an unsuccessful nonblocking Present never queues a frame.
pub(super) fn submit(probe: bool, busy: i32, mut present: impl FnMut(bool) -> i32) -> i32 {
    if probe {
        let hr = present(true);
        if hr != busy {
            return hr;
        }
    }
    present(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_sequence_and_final_status_match_the_real_outcome() {
        const BUSY: i32 = 0x887a000au32 as i32;
        for (probe, answers, flags, expected) in [
            (false, vec![0], vec![false], 0),
            (false, vec![-1], vec![false], -1),
            (true, vec![0], vec![true], 0),
            (true, vec![1], vec![true], 1),
            (true, vec![-1], vec![true], -1),
            (true, vec![BUSY, 0], vec![true, false], 0),
            (true, vec![BUSY, BUSY], vec![true, false], BUSY),
            (true, vec![BUSY, -1], vec![true, false], -1),
        ] {
            let mut seen = Vec::new();
            let mut iter = answers.into_iter();
            let result = submit(probe, BUSY, |flag| {
                seen.push(flag);
                iter.next().unwrap()
            });
            assert_eq!((result, seen, iter.next()), (expected, flags, None));
        }
    }
}
