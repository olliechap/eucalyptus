//! Working memory that jobs borrow: as many as run at once, made once and kept.

use std::ops::{Deref, DerefMut};
use std::sync::{Mutex, PoisonError};

/// One thread alone gets the same one each time.
pub(crate) struct Pool<T>(Mutex<Vec<Box<T>>>);

impl<T> Default for Pool<T> {
    fn default() -> Self {
        Pool(Mutex::default())
    }
}

impl<T> Pool<T> {
    pub fn lend(&self, make: impl FnOnce() -> T) -> Lent<'_, T> {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner).pop();
        Lent {
            item: Some(kept.unwrap_or_else(|| Box::new(make()))),
            pool: self,
        }
    }

    /// Calls `f` with each that is not lent.
    pub fn each(&self, f: impl FnMut(&mut T)) {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.iter_mut().map(|item| &mut **item).for_each(f);
    }
}

/// Goes back when it is dropped.
pub(crate) struct Lent<'a, T> {
    /// `None` only as it goes back.
    item: Option<Box<T>>,
    pool: &'a Pool<T>,
}

impl<T> Deref for Lent<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.item.as_ref().expect("still lent")
    }
}

impl<T> DerefMut for Lent<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.item.as_mut().expect("still lent")
    }
}

impl<T> Drop for Lent<'_, T> {
    fn drop(&mut self) {
        let mut kept = self.pool.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.extend(self.item.take());
    }
}
