use std::io::{self, Read};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Shared pacing rate limiter across parallel transfer workers.
pub struct BandwidthLimiter {
    bytes_per_sec: f64,
    next_slot: Mutex<Instant>,
}

impl BandwidthLimiter {
    pub fn from_kbps(kbps: u64) -> Option<Arc<Self>> {
        if kbps == 0 {
            return None;
        }
        Some(Arc::new(Self {
            bytes_per_sec: (kbps as f64) * 1024.0,
            next_slot: Mutex::new(Instant::now()),
        }))
    }

    pub fn acquire(&self, bytes: usize) {
        if bytes == 0 {
            return;
        }
        let needed = Duration::from_secs_f64(bytes as f64 / self.bytes_per_sec);
        let sleep_for = {
            let mut next = self.next_slot.lock().unwrap();
            let now = Instant::now();
            let start = if *next > now { *next } else { now };
            let wait = start.saturating_duration_since(now);
            *next = start + needed;
            wait
        };
        if !sleep_for.is_zero() {
            std::thread::sleep(sleep_for);
        }
    }
}

pub struct ThrottledReader<R> {
    inner: R,
    limiter: Option<Arc<BandwidthLimiter>>,
}

impl<R: Read> ThrottledReader<R> {
    pub fn new(inner: R, limiter: Option<Arc<BandwidthLimiter>>) -> Self {
        Self { inner, limiter }
    }
}

impl<R: Read> Read for ThrottledReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let cap = if self.limiter.is_some() {
            buf.len().min(32 * 1024)
        } else {
            buf.len()
        };
        let n = self.inner.read(&mut buf[..cap])?;
        if let Some(limiter) = &self.limiter {
            limiter.acquire(n);
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limiter_paces_reads_without_zero_division() {
        assert!(BandwidthLimiter::from_kbps(0).is_none());
        let limiter = BandwidthLimiter::from_kbps(1024).unwrap();
        let data = vec![42u8; 16 * 1024];
        let mut reader = ThrottledReader::new(io::Cursor::new(data), Some(limiter));
        let mut out = Vec::new();
        reader.read_to_end(&mut out).unwrap();
        assert_eq!(out.len(), 16 * 1024);
    }
}
