//! Error-only retry deadlines for daemon I/O; successful work restores its cadence.

#[cfg_attr(not(feature = "store"), allow(dead_code))]
#[derive(Default)]
pub(crate) struct Retry {
    pub failures: u32,
    pub next_ms: u64,
}

#[cfg_attr(not(feature = "store"), allow(dead_code))]
impl Retry {
    pub fn due(&self, now_ms: u64) -> bool {
        now_ms >= self.next_ms
    }

    pub fn failed(&mut self, now_ms: u64, base_ms: u64, max_ms: u64, why: &str) -> String {
        self.failures = self.failures.saturating_add(1);
        let delay = base_ms
            .saturating_mul(1u64 << self.failures.saturating_sub(1).min(31))
            .min(max_ms);
        self.next_ms = now_ms.saturating_add(delay);
        format!(
            "{why}; failed {} time(s), next attempt at {} ms (in {} s)",
            self.failures,
            self.next_ms,
            delay / 1_000
        )
    }

    /// Whether a problem needs clearing, and the next healthy deadline.
    pub fn succeeded(&mut self, now_ms: u64, every_ms: u64) -> bool {
        let failed = self.failures != 0;
        self.failures = 0;
        self.next_ms = now_ms.saturating_add(every_ms);
        failed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadlines_grow_to_the_cap_and_success_restarts_the_schedule() {
        let mut retry = Retry::default();
        let mut now = 0;
        for (n, delay) in [10_000, 20_000, 40_000, 80_000, 160_000, 300_000, 300_000]
            .into_iter()
            .enumerate()
        {
            assert!(retry.due(now));
            let reason = retry.failed(now, 10_000, 300_000, "connection refused");
            assert!(reason.contains(&format!("failed {} time(s)", n + 1)));
            assert_eq!(retry.next_ms, now + delay);
            assert!(!retry.due(now + delay - 1));
            now += delay;
        }
        assert!(retry.succeeded(now, 10_000));
        assert_eq!(retry.failures, 0);
        assert!(!retry.due(now + 9_999));
        assert!(retry.due(now + 10_000));
        retry.failed(now + 10_000, 10_000, 300_000, "another outage");
        assert_eq!(retry.next_ms, now + 20_000);
        assert_eq!(retry.failures, 1);
    }
}
