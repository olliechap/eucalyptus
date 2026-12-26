//! The `euc-speech` thread, for the voices whose calls may block or must not run on the window's
//! thread: SAPI (COM) and speech-dispatcher (a socket). It exists while its [`Worker`] does and
//! sleeps on a short queue otherwise.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use super::{SpeechBackend, SpeechParams, Utterance};

/// The most utterances that wait for the thread.
const QUEUE: usize = 8;
/// How long a dropped worker waits for the thread before it leaves it to finish by itself.
const JOIN: Duration = Duration::from_millis(200);

/// A voice as the thread runs it. Its calls may block.
pub(super) trait Voice {
    fn speak(&mut self, utterance: &Utterance);
    fn stop(&mut self);
    fn set_params(&mut self, params: SpeechParams);
}

/// What waits for the thread.
#[derive(Default)]
struct Inbox {
    queue: VecDeque<Utterance>,
    /// Stop what is being said, before anything in `queue`.
    stop: bool,
    params: Option<SpeechParams>,
    quit: bool,
    /// The thread has ended.
    done: bool,
}

impl Inbox {
    /// Queues `utterance`: one that interrupts clears what waits, and a full queue drops its
    /// oldest that does not interrupt.
    fn push(&mut self, utterance: Utterance) {
        if utterance.interrupt {
            self.queue.clear();
        } else if self.queue.len() >= QUEUE {
            let oldest = self.queue.iter().position(|u| !u.interrupt).unwrap_or(0);
            self.queue.remove(oldest);
        }
        self.queue.push_back(utterance);
    }

    fn stop(&mut self) {
        self.queue.clear();
        self.stop = true;
    }
}

#[derive(Default)]
struct Shared {
    inbox: Mutex<Inbox>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inbox> {
        self.inbox.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, f: impl FnOnce(&mut Inbox)) {
        f(&mut self.lock());
        self.changed.notify_all();
    }
}

/// The caller's end of the thread.
pub(super) struct Worker {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    /// Starts the thread, which makes the voice with `open`; `None`, with a warning, when the
    /// system gives no thread.
    #[cfg_attr(not(feature = "speech"), allow(dead_code))]
    pub(super) fn start<V: Voice>(
        open: impl FnOnce() -> V + Send + 'static,
    ) -> Option<Box<dyn SpeechBackend>> {
        let shared = Arc::new(Shared::default());
        let theirs = Arc::clone(&shared);
        let builder = std::thread::Builder::new().name("euc-speech".into());
        match crate::spawn_guarded(builder, move || {
            // Says the thread has ended however it ends, so a drop does not wait for nothing.
            struct Done(Arc<Shared>);
            impl Drop for Done {
                fn drop(&mut self) {
                    self.0.change(|inbox| inbox.done = true);
                }
            }
            let done = Done(theirs);
            run(&done.0, open());
        }) {
            Ok(thread) => Some(Box::new(Self {
                shared,
                thread: Some(thread),
            })),
            Err(err) => {
                crate::report!("speech: no thread for the voice, menus are not narrated: {err}");
                None
            }
        }
    }
}

/// The thread's loop: settings first, then a stop, then the next utterance.
fn run(shared: &Shared, mut voice: impl Voice) {
    loop {
        let (params, stop, next) = {
            let mut inbox = shared.lock();
            loop {
                if inbox.quit {
                    drop(inbox);
                    voice.stop();
                    return;
                }
                if inbox.stop || inbox.params.is_some() || !inbox.queue.is_empty() {
                    break;
                }
                inbox = shared
                    .changed
                    .wait(inbox)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            (
                inbox.params.take(),
                std::mem::take(&mut inbox.stop),
                inbox.queue.pop_front(),
            )
        };
        if let Some(params) = params {
            voice.set_params(params);
        }
        if stop {
            voice.stop();
        }
        if let Some(utterance) = next {
            voice.speak(&utterance);
        }
    }
}

impl SpeechBackend for Worker {
    fn speak(&mut self, utterance: &Utterance) {
        self.shared.change(|inbox| inbox.push(utterance.clone()));
    }

    fn stop(&mut self) {
        self.shared.change(Inbox::stop);
    }

    fn set_params(&mut self, params: SpeechParams) {
        self.shared.change(|inbox| inbox.params = Some(params));
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.shared.change(|inbox| inbox.quit = true);
        let (inbox, _) = self
            .shared
            .changed
            .wait_timeout_while(self.shared.lock(), JOIN, |inbox| !inbox.done)
            .unwrap_or_else(PoisonError::into_inner);
        let done = inbox.done;
        drop(inbox);
        // A voice still inside a call that blocks ends by itself once the call returns.
        if done && let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{channel, Receiver, Sender};

    use super::*;

    fn say(text: &str, interrupt: bool) -> Utterance {
        Utterance {
            text: text.into(),
            language: String::new(),
            interrupt,
        }
    }

    fn texts(inbox: &Inbox) -> Vec<&str> {
        inbox.queue.iter().map(|u| u.text.as_str()).collect()
    }

    #[test]
    fn the_queue_is_bounded_and_an_interrupt_clears_it() {
        let mut inbox = Inbox::default();
        inbox.push(say("first", true));
        for i in 1..=8 {
            inbox.push(say(&i.to_string(), false));
        }
        // Full: the oldest that does not interrupt went.
        assert_eq!(texts(&inbox), ["first", "2", "3", "4", "5", "6", "7", "8"]);
        inbox.push(say("now", true));
        assert_eq!(texts(&inbox), ["now"]);
        inbox.stop();
        assert!(inbox.queue.is_empty() && inbox.stop);
    }

    /// Reports each call; `speak` then waits for a word from the test.
    struct Slow(Sender<String>, Receiver<()>);

    impl Voice for Slow {
        fn speak(&mut self, utterance: &Utterance) {
            let _ = self.0.send(utterance.text.clone());
            let _ = self.1.recv();
        }
        fn stop(&mut self) {
            let _ = self.0.send("(stop)".into());
        }
        fn set_params(&mut self, params: SpeechParams) {
            let _ = self.0.send(format!("(rate {})", params.rate_percent));
        }
    }

    #[test]
    fn a_blocked_voice_never_blocks_the_caller_and_the_thread_ends_with_the_worker() {
        let (said, heard) = channel();
        let (go, wait) = channel();
        let mut worker = Worker::start(move || Slow(said, wait)).expect("a thread");
        worker.set_params(SpeechParams {
            rate_percent: 150,
            volume_percent: 100,
        });
        assert_eq!(heard.recv().unwrap(), "(rate 150)");
        worker.speak(&say("one", false));
        assert_eq!(heard.recv().unwrap(), "one");
        // The voice is inside `speak`: these queue, and only the last is said.
        worker.speak(&say("two", false));
        worker.speak(&say("three", true));
        go.send(()).unwrap();
        assert_eq!(heard.recv().unwrap(), "three");
        go.send(()).unwrap();
        drop(worker);
        assert_eq!(heard.recv().unwrap(), "(stop)");
        assert!(heard.recv().is_err(), "the thread is gone");
    }
}
