//! Simple fixed-window in-memory rate limiter for abuse-sensitive routes.
//! It holds at most a fixed number of keys; when full of live entries, new
//! keys pass untracked (fail open) so flooding it can't lock real users out.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const SWEEP_THRESHOLD: usize = 4096;
const MAX_ENTRIES: usize = 8192;
const SWEEP_INTERVAL: Duration = Duration::from_secs(30);
const MAX_KEY_BYTES: usize = 128;

#[derive(Debug)]
struct State {
    buckets: HashMap<String, (Instant, u32)>,
    last_sweep: Instant,
    last_full_warning: Option<Instant>,
}

#[derive(Clone, Debug)]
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
                last_full_warning: None,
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
        // Table full of live entries (many addresses within one window):
        // let the newcomer through untracked rather than refuse everyone new.
        // Existing limits are kept, and per-account limits (such as wrong
        // codes per email) still apply behind this one.
        if st.buckets.len() >= self.max_entries {
            if st
                .last_full_warning
                .is_none_or(|t| now.duration_since(t) >= SWEEP_INTERVAL)
            {
                tracing::warn!(
                    entries = st.buckets.len(),
                    "rate limiter full, letting new keys through untracked"
                );
                st.last_full_warning = Some(now);
            }
            return true;
        }
        st.buckets.insert(key.to_string(), (now, 1));
        true
    }
}

/// How many AI lead reads one person and one office may use.
#[derive(Clone, Copy, Debug)]
pub struct AiLimits {
    /// Reads per person in each `window`.
    pub per_person: u32,
    /// Reads per office (everyone in it together) in each `window`.
    pub per_office: u32,
    /// Reads per person in each `day`, so a steady drip can't run all day.
    pub per_person_daily: u32,
    pub window: Duration,
    /// The long window for `per_person_daily` (a day outside tests).
    pub day: Duration,
}

impl Default for AiLimits {
    fn default() -> Self {
        Self {
            per_person: 20,
            per_office: 60,
            per_person_daily: 300,
            window: Duration::from_secs(600),
            day: Duration::from_secs(24 * 60 * 60),
        }
    }
}

/// One AI budget shared by every way a lead reaches the AI (the app's paste
/// box, Telegram and WhatsApp), so each paid model call counts once against
/// the person and their office, whichever channel it came from. Clones share
/// the same counts.
#[derive(Clone, Debug)]
pub struct AiBudget {
    person: RateLimiter,
    person_daily: RateLimiter,
    office: RateLimiter,
}

impl AiBudget {
    pub fn new(limits: AiLimits) -> Self {
        Self {
            person: RateLimiter::new(limits.per_person, limits.window),
            person_daily: RateLimiter::new(limits.per_person_daily, limits.day),
            office: RateLimiter::new(limits.per_office, limits.window),
        }
    }

    /// `true` if `user` in `office` may make one more AI read now; counts it.
    pub fn allow(&self, user: i64, office: i64) -> bool {
        self.person.check(&user.to_string())
            && self.person_daily.check(&user.to_string())
            && self.office.check(&office.to_string())
    }
}

impl Default for AiBudget {
    fn default() -> Self {
        Self::new(AiLimits::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small_budget() -> AiBudget {
        AiBudget::new(AiLimits {
            per_person: 2,
            per_office: 3,
            per_person_daily: 4,
            window: Duration::from_millis(40),
            day: Duration::from_secs(60),
        })
    }

    #[test]
    fn ai_budget_caps_each_person() {
        let budget = small_budget();
        assert!(budget.allow(1, 100));
        assert!(budget.allow(1, 100));
        assert!(!budget.allow(1, 100));
        assert!(
            budget.allow(2, 200),
            "someone else still has their own budget"
        );
    }

    #[test]
    fn ai_budget_caps_a_whole_office() {
        let budget = small_budget();
        assert!(budget.allow(1, 100));
        assert!(budget.allow(2, 100));
        assert!(budget.allow(3, 100));
        assert!(!budget.allow(4, 100), "a fourth person in the same office");
        assert!(budget.allow(5, 200), "other offices are not affected");
    }

    #[test]
    fn ai_budget_has_a_daily_cap_per_person() {
        let budget = small_budget();
        for _ in 0..2 {
            assert!(budget.allow(1, 100));
            assert!(budget.allow(1, 100));
            std::thread::sleep(Duration::from_millis(50));
        }
        // The short window has reset, but four reads already used today.
        assert!(!budget.allow(1, 100));
    }

    #[test]
    fn ai_budget_clones_share_one_budget() {
        let budget = small_budget();
        let other_channel = budget.clone();
        assert!(budget.allow(1, 100));
        assert!(other_channel.allow(1, 100));
        assert!(!budget.allow(1, 100));
    }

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
    fn a_full_table_lets_newcomers_in_and_keeps_existing_limits() {
        let limiter = RateLimiter::with_capacity(1, Duration::from_secs(60), 2);
        assert!(limiter.check("a"));
        assert!(!limiter.check("a"));
        assert!(limiter.check("b"));
        // Table full of live entries: a new key is let through (not tracked),
        // so filling the table can't lock every new visitor out...
        assert!(limiter.check("c"));
        assert!(limiter.check("c"));
        // ...while keys already over their limit stay limited.
        assert!(!limiter.check("a"));
    }
}
