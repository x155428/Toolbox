use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

#[derive(Debug)]
struct Bucket {
    tokens: f64,
    capacity: f64,
    rate: f64,
    last: Instant,
}

impl Bucket {
    fn new(capacity: f64, rate: f64) -> Self {
        Self {
            tokens: capacity,
            capacity,
            rate,
            last: Instant::now(),
        }
    }

    fn allow(&mut self) -> bool {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + elapsed * self.rate).min(self.capacity);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

#[derive(Debug, Default)]
pub struct RateLimiter {
    ip_buckets: Mutex<HashMap<String, Bucket>>,
    api_buckets: Mutex<HashMap<String, Bucket>>,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn allow_ip(&self, ip: &str, rate: f64, burst: usize) -> bool {
        let mut map = self.ip_buckets.lock().unwrap();
        let bucket = map
            .entry(ip.to_string())
            .or_insert_with(|| Bucket::new(burst as f64, rate));
        bucket.rate = rate;
        bucket.capacity = burst as f64;
        bucket.allow()
    }

    pub fn allow_api(&self, path: &str, rate: f64, burst: usize) -> bool {
        let mut map = self.api_buckets.lock().unwrap();
        let bucket = map
            .entry(path.to_string())
            .or_insert_with(|| Bucket::new(burst as f64, rate));
        bucket.rate = rate;
        bucket.capacity = burst as f64;
        bucket.allow()
    }

    pub fn stats(&self) -> (usize, usize) {
        let ip = self.ip_buckets.lock().unwrap().len();
        let api = self.api_buckets.lock().unwrap().len();
        (ip, api)
    }

    /// 对应 Go 版 clearInactiveEntries：删除超过 `idle` 未使用的记录
    pub fn cleanup_idle(&self, idle: std::time::Duration) {
        let now = Instant::now();
        self.ip_buckets
            .lock()
            .unwrap()
            .retain(|_, b| now.duration_since(b.last) <= idle);
        self.api_buckets
            .lock()
            .unwrap()
            .retain(|_, b| now.duration_since(b.last) <= idle);
    }
}
