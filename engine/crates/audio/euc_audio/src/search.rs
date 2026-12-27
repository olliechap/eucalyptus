//! The search for an output device while there is none (AUD-32): on a thread of its own, because
//! asking a system for its devices, and closing or opening one, can take longer than a frame.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use web_time::Instant;

use crate::output::{open_stream, FeedLink, HostRef, StreamRef};
use crate::rt::RtShared;
use crate::{AudioConfig, OutputInfo};

/// The time between two looks: it grows from the first to the last, so a headset that is only
/// being swapped is heard soon and a computer without sound is not asked every second.
const LOOK_EVERY: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(4)];

/// What a search needs.
pub(crate) struct Look {
    /// The stream whose device went away, dropped before its host.
    pub gone: Option<StreamRef>,
    pub host: HostRef,
    /// Before the first look.
    pub wait: Duration,
    pub config: AudioConfig,
    /// What the mixer renders.
    pub channels: usize,
    pub shared: Arc<RtShared>,
}

/// A stream a search opened, silent until it is given the renderer.
pub(crate) struct Found {
    pub info: OutputInfo,
    pub stream: StreamRef,
    pub link: FeedLink,
    pub host: HostRef,
}

impl Look {
    /// One look: the device the host finds, opened. A device that does not open is tried again
    /// next time, or the next one the host finds.
    fn once(&mut self) -> Option<(OutputInfo, StreamRef, FeedLink)> {
        let info = self.host.find(&self.config).ok()?;
        let rate = self.config.sample_rate;
        let opened = open_stream(&mut self.host, &info, self.channels, rate, &self.shared);
        opened.ok().map(|(stream, link)| (info, stream, link))
    }

    /// Looks until there is a device, or `stop`.
    fn until_found(mut self, stop: &AtomicBool) -> Option<Found> {
        self.gone = None;
        let mut every = LOOK_EVERY[0];
        let mut wait = self.wait;
        loop {
            let from = Instant::now();
            while from.elapsed() < wait && !stop.load(Ordering::Acquire) {
                std::thread::park_timeout(wait.saturating_sub(from.elapsed()));
            }
            if stop.load(Ordering::Acquire) {
                return None;
            }
            if let Some((info, stream, link)) = self.once() {
                return Some(Found {
                    info,
                    stream,
                    link,
                    host: self.host,
                });
            }
            wait = every;
            every = (every * 2).min(LOOK_EVERY[1]);
        }
    }
}

/// A search under way. Dropping it ends it.
pub(crate) enum Search {
    There {
        thread: Option<JoinHandle<Option<Found>>>,
        stop: Arc<AtomicBool>,
    },
    /// Where no thread starts, as in a browser: one look at a time from the caller's.
    Here {
        look: Option<Box<Look>>,
        from: Instant,
    },
}

impl Search {
    pub fn start(look: Look) -> Self {
        // Left where it can be taken back if the thread does not start.
        let slot = Arc::new(Mutex::new(Some(look)));
        if !cfg!(target_arch = "wasm32") {
            let stop = Arc::<AtomicBool>::default();
            let (theirs, stopped) = (Arc::clone(&slot), Arc::clone(&stop));
            let run = move || {
                let look = theirs.lock().unwrap_or_else(PoisonError::into_inner).take();
                let found = look.and_then(|look| look.until_found(&stopped));
                euc_memory::flush_thread_counters();
                found
            };
            let name = std::thread::Builder::new().name("euc-audio-search".into());
            if let Ok(thread) = euc_platform::spawn_guarded(name, run) {
                return Self::There {
                    thread: Some(thread),
                    stop,
                };
            }
        }
        let mut look = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(look) = &mut look {
            look.gone = None;
        }
        Self::Here {
            look: look.map(Box::new),
            from: Instant::now(),
        }
    }

    /// What it opened, once it has.
    pub fn poll(&mut self) -> Option<Found> {
        match self {
            Self::There { thread, .. } => {
                // A host that panicked ends the search, and the engine stays without a device.
                let done = thread.take_if(|thread| thread.is_finished())?;
                done.join().ok().flatten()
            }
            Self::Here { look: slot, from } => {
                let look = slot.as_mut()?;
                if from.elapsed() < look.wait {
                    return None;
                }
                *from = Instant::now();
                look.wait = LOOK_EVERY[1];
                let (info, stream, link) = look.once()?;
                let host = slot.take()?.host;
                Some(Found {
                    info,
                    stream,
                    link,
                    host,
                })
            }
        }
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        if let Self::There { thread, stop } = self {
            stop.store(true, Ordering::Release);
            if let Some(thread) = thread.take() {
                thread.thread().unpark();
                let _ = thread.join();
            }
        }
    }
}
