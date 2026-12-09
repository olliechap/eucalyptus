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
//!
//! What must be pinned (SCRIPT-32, `reviews/p4m-script32-plan-ruling.md` R1): anything that
//! plugin code can reach, through the world or through a value a host system takes from the
//! world, and that can outlive the plugin's mapping in the host process. That covers a registry
//! keeping a trait object or `fn`, an `Arc` clone the host keeps, a host static or thread-local
//! a host code path writes, queued work (pinned, or drained at the swap's sync point), a
//! `&'static` into a plugin's data (copy it, or pin its address: an image's range covers its
//! data too), and the drop glue of a held value ([`Pinned`] keeps its pin until the value is
//! gone). `xtask check-code-pins` lists every such holder in a classified allowlist.
//!
//! A process that loads no plugin library is out of scope, and so are a plugin's own statics:
//! a plugin is a `cdylib` that links its own copy of every engine crate, so a static it writes
//! is one the host never reads, and this module is the only one whose statics are linked to
//! the host's ([`link`]). Two changes would bring those back into scope (R3): another crate
//! that links its statics to the host's, whose statics then become host holders, and an engine
//! built as a shared `dylib`, where [`CodePin::of_type`] for an engine type would resolve into
//! the engine's image. `euc_script`'s plugin tests check that a pin a plugin takes lies inside
//! its own image.
//!
//! How a holder takes a pin, inside its registration function, never in its caller's code:
//! - a plugin `fn`: [`CodePin::new`] with its address;
//! - a value of a generic type `P` (`add_policy(impl RelevancyPolicy)`): [`Pinned::of`], whose
//!   [`CodePin::of_type`] is compiled with `P` in the caller's crate;
//! - a `Box<dyn Trait>`: the trait carries [`code_pin_method!`](crate::code_pin_method), a provided method compiled
//!   into the crate that implements the trait, and the holder calls it fully qualified
//!   (`Trait::code_pin(&*value, HOLDER)`) and keeps the value in [`Pinned::new`].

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

/// A held value and the pin on its code, so the pin lives exactly as long as the value. The
/// value is dropped first (fields drop in declaration order), so its drop glue, which a plugin
/// compiled, runs while the pin still refuses the unmap. Not `Clone`; share one as
/// `Arc<Pinned<T>>`.
pub struct Pinned<T> {
    value: T,
    pin: CodePin,
}

impl<T> Pinned<T> {
    /// `value` kept with `pin`, the pin a holder took on its code, for example through the
    /// value's trait's [`code_pin_method!`](crate::code_pin_method).
    pub fn new(value: T, pin: CodePin) -> Self {
        Self { value, pin }
    }

    /// `value` pinned by its own type: [`CodePin::of_type::<T>`], instantiated in the crate
    /// that names `T`. A holder calls it inside its generic registration function, so for a
    /// plugin's type the address is in the plugin's image.
    pub fn of(value: T, holder: impl Into<String>) -> Self {
        let pin = CodePin::of_type::<T>(holder);
        Self { value, pin }
    }

    /// The pin.
    pub fn pin(&self) -> &CodePin {
        &self.pin
    }
}

impl<T> std::ops::Deref for Pinned<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> std::ops::DerefMut for Pinned<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.value
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Pinned<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pinned")
            .field("value", &self.value)
            .field("pin", &self.pin)
            .finish()
    }
}

/// The provided method a trait whose objects a holder keeps outside the world carries
/// (SCRIPT-32): `fn code_pin(&self, holder: &str) -> CodePin`, which pins the implementing
/// type. Put it in the trait's body: `euc_kernel::code_pin_method!();`. A provided method is in
/// the trait's vtable and compiled into the crate that implements the trait, so for a plugin's
/// type the pin is in the plugin's image. It never carries `where Self: Sized`, which would
/// take it out of the vtable, and a holder calls it fully qualified.
#[macro_export]
macro_rules! code_pin_method {
    () => {
        /// A pin on this value's code, which a holder outside the world keeps beside it
        /// (`euc_kernel::code_pin`, SCRIPT-32). Provided: do not override it. The host relies
        /// on it being compiled into the crate that implements the trait, so that a plugin's
        /// pin is in the plugin's image; an override that pins anything else lets the host
        /// unmap code this value still runs.
        fn code_pin(&self, holder: &str) -> $crate::code_pin::CodePin {
            $crate::code_pin::CodePin::of_type::<Self>(holder)
        }
    };
}

/// An engine trait that carries [`code_pin_method!`](crate::code_pin_method) and nothing else, for `euc_script`'s plugin
/// tests: a plugin library implements it for its own type, so the host can check that a
/// provided method of a trait defined in an engine crate pins code inside the plugin's image
/// (SCRIPT-32, `reviews/p4m-script32-plan-ruling.md` R3). Not for games.
#[doc(hidden)]
pub trait CrossCrateProbe: Send {
    crate::code_pin_method!();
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

    trait Hook: Send {
        crate::code_pin_method!();
        fn run(&self) -> u32;
    }

    /// Asserts at its drop that its own pin is still live: a held value's drop glue runs
    /// while its pin refuses the unmap.
    struct Checks(&'static str, std::sync::Arc<std::sync::atomic::AtomicBool>);

    impl Hook for Checks {
        fn run(&self) -> u32 {
            7
        }
    }

    impl Drop for Checks {
        fn drop(&mut self) {
            let live = any().iter().any(|name| name == self.0);
            self.1.store(live, Ordering::SeqCst);
        }
    }

    #[test]
    fn a_pinned_value_drops_before_its_pin() {
        let seen = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let name = "code_pin test: pinned dyn hook";
        let boxed: Box<dyn Hook> = Box::new(Checks(name, seen.clone()));
        let pin = Hook::code_pin(&*boxed, name);
        let held = Pinned::new(boxed, pin);
        assert_eq!(
            held.run(),
            7,
            "the value is reached through the pin's holder"
        );
        assert!(any().iter().any(|n| n == name));
        drop(held);
        assert!(
            seen.load(Ordering::SeqCst),
            "the pin outlived the value's drop"
        );
        assert!(!any().iter().any(|n| n == name), "and went with the holder");
    }

    #[test]
    fn a_provided_method_and_pinned_of_pin_the_implementing_type() {
        // Both resolve to `marker::<Checks>`, so the two pins share one address.
        let seen = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let dyn_name = "code_pin test: dyn path";
        let boxed: Box<dyn Hook> = Box::new(Checks(dyn_name, seen.clone()));
        let by_dyn = Hook::code_pin(&*boxed, dyn_name);
        let by_type = Pinned::of(Checks("code_pin test: generic path", seen), "generic path");
        let direct = CodePin::of_type::<Checks>("direct");
        if cfg!(miri) {
            // Rust does not promise one address per function instance, and Miri gives every
            // `fn` pointer it makes an address of its own. What unloading relies on is that each
            // address lies in the image that compiled `marker::<Checks>`, which holds for any
            // of them; Miri runs no images, so here each path only has to pin a live address.
            for addr in [by_dyn.addr(), by_type.pin().addr(), direct.addr()] {
                assert_ne!(addr, 0);
            }
            assert!(any().iter().any(|n| n == dyn_name));
            assert!(any().iter().any(|n| n == "generic path"));
        } else {
            assert_eq!(by_dyn.addr(), by_type.pin().addr());
            assert_eq!(by_dyn.addr(), direct.addr());
        }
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
