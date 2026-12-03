//! Simple fixed-window in-memory rate limiter for abuse-sensitive routes.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const SWEEP_THRESHOLD: usize = 4096;
const MAX_ENTRIES: usize = 8192;
const SWEEP_INTERVAL: Duration = Duration::from_secs(30);
const MAX_KEY_BYTES: usize = 128;

struct State {
    buckets: HashMap<String, (Instant, u32)>,
    last_sweep: Instant,
}

#[derive(Clone)]
pub struct RateLimiter {
    max_requests: u32,
    window: Duration,
    max_entries: usize,
    state: Arc<Mutex<State>>,
}

impl RateLimiter {
    pub fn new(max_requests: u32, window: Duration) -> Self {
        Self::with_capacity(max_requests, window, MAX_ENTRIES)
    }

    fn with_capacity(max_requests: u32, window: Duration, max_entries: usize) -> Self {
        Self {
            max_requests,
            window,
            max_entries,
            state: Arc::new(Mutex::new(State {
                buckets: HashMap::new(),
                last_sweep: Instant::now(),
            })),
        }
    }

    /// Returns `true` if `key` is within its budget for the current window.
    pub fn check(&self, key: &str) -> bool {
        if key.len() > MAX_KEY_BYTES {
            return false;
        }
        let now = Instant::now();
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let at_cap = st.buckets.len() >= self.max_entries;
        if at_cap
            || (st.buckets.len() >= SWEEP_THRESHOLD
                && now.duration_since(st.last_sweep) >= SWEEP_INTERVAL)
        {
            st.buckets
                .retain(|_, (started, _)| now.duration_since(*started) < self.window);
            st.last_sweep = now;
        }
        if let Some((started, count)) = st.buckets.get_mut(key) {
            if now.duration_since(*started) < self.window {
                if *count >= self.max_requests {
                    return false;
                }
                *count += 1;
                return true;
            }
            *started = now;
            *count = 1;
            return true;
        }
        // Fail closed at max capacity instead of clearing active bans.
        if st.buckets.len() >= self.max_entries {
            return false;
        }
        st.buckets.insert(key.to_string(), (now, 1));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_limit_per_key_and_resets_after_window() {
        let limiter = RateLimiter::new(2, Duration::from_millis(40));
        assert!(limiter.check("a"));
        assert!(limiter.check("a"));
        assert!(!limiter.check("a"));
        assert!(limiter.check("b"));
        std::thread::sleep(Duration::from_millis(50));
        assert!(limiter.check("a"));
    }

    #[test]
    fn fails_closed_at_capacity_without_clearing_existing_limits() {
        let limiter = RateLimiter::with_capacity(1, Duration::from_secs(60), 2);
        assert!(limiter.check("a"));
        assert!(!limiter.check("a"));
        assert!(limiter.check("b"));
        // Capacity full: new unknown key is refused, existing ban stays intact.
        assert!(!limiter.check("c"));
        assert!(!limiter.check("a"));
    }
}
