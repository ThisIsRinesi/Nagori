//! Cancellation belongs to a short-lived evaluation, never the collector thread.
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
thread_local! {static TOKEN:std::cell::RefCell<Option<Arc<AtomicBool>>>=const{std::cell::RefCell::new(None)};}
#[derive(Debug)]
pub struct Cancelled;
impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("analysis cancelled")
    }
}
impl std::error::Error for Cancelled {}
pub fn cancelled() -> bool {
    TOKEN.with(|t| {
        t.borrow()
            .as_ref()
            .is_some_and(|v| v.load(Ordering::Relaxed))
    })
}
pub fn enabled() -> bool {
    TOKEN.with(|t| t.borrow().is_some())
}
pub fn checkpoint() -> anyhow::Result<()> {
    anyhow::ensure!(!cancelled(), Cancelled);
    Ok(())
}
pub fn scoped<T>(
    token: Arc<AtomicBool>,
    f: impl FnOnce() -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    struct Reset(Option<Arc<AtomicBool>>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TOKEN.with(|t| *t.borrow_mut() = self.0.take());
        }
    }
    let _reset = Reset(TOKEN.with(|t| t.replace(Some(token))));
    checkpoint()?;
    f()
}
