//! Code pins (SCRIPT-31): a process-wide record of code addresses that a holder outside the
//! `World` keeps, so a plugin host can refuse to unmap a library whose code is still held.
//!
//! A holder that keeps a plugin-supplied `fn` (or a trait object) where replacing the world does
//! not drop it, such as a replication server's keyframe source, makes a [`CodePin`] with the
//! code's address and keeps it beside the code. Dropping the pin removes it. Before a plugin
//! host unmaps a library it asks [`unmap_if_clear`] whether any live pin lies inside the
//! library's image, and unmaps only when none does; the check and the unmap run under one lock,
//! so no pin can enter the range between them.
//!
//! The registry only records addresses: it never calls or reads them, and has no unsafe code.
//! Registration is rare (a holder's setup), so one mutex is enough.
//!
//! A plugin library links its own copy of this crate, with its own statics, so a pin its code
//! makes would land in a registry the host never reads. The host therefore hands the library
//! its own registry ([`host_registry`]) before it calls any of the plugin's code, through a
//! symbol the plugin export macro writes and the host requires, and the library's copy of this
//! crate adds every pin to it from then on ([`link`]). Each pin keeps the registry it was added
//! to and is removed from that one, so ids, which each registry counts on its own, never meet. Both copies are built from
//! the same source by the same toolchain (the plugin header's fingerprint proves it), so the
//! registry has one layout on both sides.

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

struct Entry {
    id: u64,
    name: String,
    addr: usize,
}

/// The pins of one process. Only the host's is used once a plugin library is linked to it.
pub struct Registry {
    pins: Mutex<Vec<Entry>>,
    next_id: AtomicU64,
}

impl Registry {
    const fn new() -> Self {
        Self {
            pins: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(1),
        }
    }

    /// The registry's pins, whether or not a thread panicked while holding them: every change
    /// is one `push` or `swap_remove`, which leaves the list whole.
    fn lock(&self) -> MutexGuard<'_, Vec<Entry>> {
        self.pins
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

static LOCAL: Registry = Registry::new();

/// The host's registry, in a plugin library's copy of this crate once the host linked it.
static LINKED: OnceLock<&'static Registry> = OnceLock::new();

fn registry() -> &'static Registry {
    LINKED.get().copied().unwrap_or(&LOCAL)
}

/// The registry this copy of the crate adds pins to: the one a plugin host passes to a
/// library's [`link`].
pub fn host_registry() -> &'static Registry {
    registry()
}

/// Makes this copy of the crate add its pins to `host`'s registry. A plugin library's copy
/// calls it with the registry its host passed, before the plugin registers anything; the
/// first link holds. Calling it in the host itself, with its own registry, changes nothing.
pub fn link(host: &'static Registry) {
    let _ = LINKED.set(host);
}

/// The pins of the registry this copy of the crate adds to.
fn pins() -> MutexGuard<'static, Vec<Entry>> {
    registry().lock()
}

/// An empty function whose address is in the image of the crate that instantiates it: generic
/// code is compiled into the crate that names its type arguments.
fn marker<T: ?Sized>() {}

/// One code address held outside the `World`, named for the error that refuses an unload.
/// Removed from the registry when dropped. Not `Clone`: one pin, one holder.
#[must_use = "a pin is removed when dropped; keep it beside the code it pins"]
pub struct CodePin {
    id: u64,
    addr: usize,
    /// The registry the pin was added to, and is removed from.
    registry: &'static Registry,
}

impl CodePin {
    /// Pins `addr`, the address of code the caller keeps, for example `hook as usize` for a
    /// `fn` pointer. `name` says what holds it ("`game::Doors` keyframe source").
    pub fn new(name: impl Into<String>, addr: usize) -> Self {
        Self::new_in(registry(), name.into(), addr)
    }

    fn new_in(registry: &'static Registry, name: String, addr: usize) -> Self {
        let id = registry.next_id.fetch_add(1, Ordering::Relaxed);
        registry.lock().push(Entry { id, name, addr });
        Self { id, addr, registry }
    }

    /// Pins the code of type `T`: the address of a function instantiated for `T` in the crate
    /// that calls this, which for a type a plugin defines is inside the plugin's image. A holder
    /// of a boxed trait object can get the same address from a provided trait method that calls
    /// this with `Self`, which is compiled into the implementing crate.
    pub fn of_type<T: ?Sized>(name: impl Into<String>) -> Self {
        Self::new(name, marker::<T> as fn() as usize)
    }

    /// The pinned address.
    pub fn addr(&self) -> usize {
        self.addr
    }
}

impl Drop for CodePin {
    fn drop(&mut self) {
        let mut pins = self.registry.lock();
        if let Some(k) = pins.iter().position(|entry| entry.id == self.id) {
            pins.swap_remove(k);
        }
    }
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registry").finish_non_exhaustive()
    }
}

impl std::fmt::Debug for CodePin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodePin")
            .field("addr", &format_args!("{:#x}", self.addr))
            .finish()
    }
}

/// The names of the live pins inside `range`, sorted.
pub fn pins_in(range: Range<usize>) -> Vec<String> {
    names(&pins(), Some(&range))
}

/// The names of every live pin, sorted.
pub fn any() -> Vec<String> {
    names(&pins(), None)
}

fn names(pins: &[Entry], range: Option<&Range<usize>>) -> Vec<String> {
    let mut found: Vec<String> = pins
        .iter()
        .filter(|entry| range.is_none_or(|range| range.contains(&entry.addr)))
        .map(|entry| entry.name.clone())
        .collect();
    found.sort();
    found
}

/// Calls `unmap` only if no live pin lies inside `range`, holding the registry's lock across
/// the check and the call so that no pin enters the range between them. `None` is an image
/// whose range could not be read: then any live pin refuses, which is the safe answer.
///
/// On a refusal `unmap` is dropped uncalled, and the names of the pins that refused it are
/// returned. `unmap` must not make or drop a [`CodePin`] (it would wait on the lock it runs
/// under): drop whatever holds pins before calling this, and unmap only the library here. A
/// library destructor that runs during the unmap and makes or drops a pin deadlocks.
pub fn unmap_if_clear(
    range: Option<Range<usize>>,
    unmap: impl FnOnce(),
) -> Result<(), Vec<String>> {
    let pins = pins();
    let found = names(&pins, range.as_ref());
    if !found.is_empty() {
        return Err(found);
    }
    unmap();
    drop(pins);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // The registry is process-wide and tests run in parallel, so each test looks only at
    // addresses no other test uses: a fresh heap allocation's address range.
    fn private_range(len: usize) -> (Vec<u8>, Range<usize>) {
        let block = vec![0u8; len];
        let start = block.as_ptr() as usize;
        (block, start..start + len)
    }

    #[test]
    fn a_pin_is_listed_while_it_lives_and_gone_when_dropped() {
        let (_block, range) = private_range(64);
        assert!(pins_in(range.clone()).is_empty());
        let b = CodePin::new("b hook", range.start + 8);
        let a = CodePin::new("a hook", range.start + 16);
        let _outside = CodePin::new("outside", range.end);
        assert_eq!(pins_in(range.clone()), ["a hook", "b hook"]);
        assert!(any().iter().any(|name| name == "a hook"));
        drop(b);
        assert_eq!(pins_in(range.clone()), ["a hook"]);
        drop(a);
        assert!(pins_in(range).is_empty());
    }

    #[test]
    fn unmap_runs_only_when_the_range_is_clear() {
        let (_block, range) = private_range(32);
        let pin = CodePin::new("held", range.start);
        let mut ran = false;
        let refused = unmap_if_clear(Some(range.clone()), || ran = true);
        assert_eq!(refused, Err(vec!["held".to_string()]));
        assert!(!ran);
        drop(pin);
        assert_eq!(unmap_if_clear(Some(range), || ran = true), Ok(()));
        assert!(ran);
    }

    #[test]
    fn an_unknown_range_is_refused_while_any_pin_lives() {
        let (_block, range) = private_range(8);
        let pin = CodePin::new("anywhere", range.start);
        let mut ran = false;
        let refused = unmap_if_clear(None, || ran = true).unwrap_err();
        assert!(refused.iter().any(|name| name == "anywhere"));
        assert!(!ran);
        drop(pin);
    }

    #[test]
    fn linking_the_host_s_own_registry_keeps_it() {
        let host = host_registry();
        link(host);
        assert!(std::ptr::eq(host_registry(), host));
        let (_block, range) = private_range(8);
        let pin = CodePin::new("linked", range.start);
        assert_eq!(pins_in(range.clone()), ["linked"]);
        drop(pin);
        assert!(pins_in(range).is_empty());
    }

    #[test]
    fn a_pin_s_drop_removes_it_only_from_its_own_registry() {
        // Two registries count ids from 1 each, as a library's own and its host's do, so a pin
        // made in one has the id of a pin in the other. Statics, as the real ones are, so Miri's
        // leak check sees nothing leaked.
        static A: Registry = Registry::new();
        static B: Registry = Registry::new();
        let (a, b) = (&A, &B);
        let in_a = CodePin::new_in(a, "a".into(), 0x10);
        let in_b = CodePin::new_in(b, "b".into(), 0x20);
        assert_eq!((in_a.id, in_b.id), (1, 1));
        drop(in_a);
        assert!(names(&a.lock(), None).is_empty());
        assert_eq!(
            names(&b.lock(), None),
            ["b"],
            "b's pin with the same id survives"
        );
        drop(in_b);
        assert!(names(&b.lock(), None).is_empty());
    }

    #[test]
    fn of_type_pins_code_the_caller_instantiates() {
        struct Here;
        let a = CodePin::of_type::<Here>("here");
        let b = CodePin::of_type::<u8>("u8");
        assert_ne!(a.addr(), 0);
        assert!(any().iter().any(|name| name == "here"));
        drop((a, b));
    }
}
