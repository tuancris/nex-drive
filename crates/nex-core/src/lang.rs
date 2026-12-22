use std::sync::atomic::{AtomicBool, Ordering};

static EN: AtomicBool = AtomicBool::new(false);

pub fn set_english(on: bool) {
    EN.store(on, Ordering::Relaxed);
}
pub fn is_english() -> bool {
    EN.load(Ordering::Relaxed)
}
/// Picks the string for the current UI language.
pub fn t<'a>(vi: &'a str, en: &'a str) -> &'a str {
    if is_english() { en } else { vi }
}
