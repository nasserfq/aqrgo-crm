//! Simple fixed-window in-memory rate limiter for abuse-sensitive routes.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone)]
pub struct RateLimiter {
    max_requests: u32,
    window: Duration,
    buckets: Arc<Mutex<HashMap<String, (Instant, u32)>>>,
}

impl RateLimiter {
    pub fn new(max_requests: u32, window: Duration) -> Self {
        Self {
            max_requests,
            window,
            buckets: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Returns `true` if `key` is within its budget for the current window.
    pub fn check(&self, key: &str) -> bool {
        let now = Instant::now();
        let mut map = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= 4096 {
            map.retain(|_, (started, _)| now.duration_since(*started) < self.window);
            if map.len() >= 8192 {
                map.clear();
            }
        }
        match map.get_mut(key) {
            Some((started, count)) if now.duration_since(*started) < self.window => {
                if *count >= self.max_requests {
                    false
                } else {
                    *count += 1;
                    true
                }
            }
            Some(entry) => {
                *entry = (now, 1);
                true
            }
            None => {
                map.insert(key.to_string(), (now, 1));
                true
            }
        }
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
}
