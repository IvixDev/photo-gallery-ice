//! Who may connect: the PC itself always; other devices only while network access is on,
//! and with the key from the QR code. The key is new every time the app starts.
use base64::Engine;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::RwLock;

pub struct Access {
    token: RwLock<String>,
    lan_on: AtomicBool,
}

fn new_token() -> String {
    let mut b = [0u8; 18];
    getrandom::getrandom(&mut b).expect("the system's random number generator");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

/// Compares in constant time, so the key can't be guessed from response times.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

impl Default for Access {
    fn default() -> Self {
        Self::new()
    }
}

impl Access {
    pub fn new() -> Self {
        Access { token: RwLock::new(new_token()), lan_on: AtomicBool::new(false) }
    }

    pub fn token(&self) -> String {
        self.token.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// A new key: every device that had the old one is out.
    pub fn rotate(&self) -> String {
        let t = new_token();
        *self.token.write().unwrap_or_else(|e| e.into_inner()) = t.clone();
        t
    }

    pub fn accepts(&self, candidate: &str) -> bool {
        same(candidate, &self.token())
    }

    pub fn lan_on(&self) -> bool {
        self.lan_on.load(Ordering::SeqCst)
    }

    pub fn set_lan_on(&self, on: bool) {
        self.lan_on.store(on, Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_random_and_rotate() {
        let a = Access::new();
        let b = Access::new();
        assert_ne!(a.token(), b.token());
        assert_eq!(a.token().len(), 24);
        let old = a.token();
        assert!(a.accepts(&old));
        a.rotate();
        assert!(!a.accepts(&old));
        assert!(a.accepts(&a.token()));
        assert!(!a.accepts(""));
    }
}
