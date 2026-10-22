//! A stack of app-level states. A game names its own as a `Copy` enum (boot, menu, loading,
//! play, pause, or anything else) and keeps one [`AppStates`]; the engine defines none.
//!
//! `push` covers the current state without leaving it (pause over play), `pop` leaves the top
//! and uncovers the one below, and `replace` leaves the top for another (menu to loading).
//! [`AppStates::entered`] and [`AppStates::exited`] name the state that last became or stopped
//! being current, until the game calls [`AppStates::next_frame`] at the end of the frame, so
//! systems can run once on entry or exit.

/// A game's app state type.
pub trait AppStateKind: Copy + Eq + std::fmt::Debug + Send + Sync + 'static {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppStates<S: AppStateKind> {
    stack: Vec<S>,
    entered: Option<S>,
    exited: Option<S>,
}

impl<S: AppStateKind> Default for AppStates<S> {
    fn default() -> Self {
        Self {
            stack: Vec::new(),
            entered: None,
            exited: None,
        }
    }
}

impl<S: AppStateKind> AppStates<S> {
    /// A stack holding `first`, entered this frame.
    pub fn new(first: S) -> Self {
        let mut states = Self::default();
        states.push(first);
        states
    }

    /// Makes `s` current, covering the state below without exiting it.
    pub fn push(&mut self, s: S) {
        self.stack.push(s);
        self.entered = Some(s);
    }

    /// Exits the current state and uncovers the one below, which was never exited and so is not
    /// entered again.
    pub fn pop(&mut self) -> Option<S> {
        let top = self.stack.pop()?;
        self.exited = Some(top);
        Some(top)
    }

    /// Exits the current state and enters `s` in its place. On an empty stack it pushes `s`.
    pub fn replace(&mut self, s: S) {
        if let Some(top) = self.stack.pop() {
            self.exited = Some(top);
        }
        self.push(s);
    }

    pub fn current(&self) -> Option<S> {
        self.stack.last().copied()
    }

    /// The state that last became current this frame through `push` or `replace`.
    pub fn entered(&self) -> Option<S> {
        self.entered
    }

    /// The state that last stopped being current this frame through `pop` or `replace`.
    pub fn exited(&self) -> Option<S> {
        self.exited
    }

    /// Run condition: `s` is current.
    pub fn in_state(&self, s: S) -> bool {
        self.current() == Some(s)
    }

    /// Run condition: `s` is anywhere on the stack, current or covered.
    pub fn in_stack(&self, s: S) -> bool {
        self.stack.contains(&s)
    }

    /// The states from the bottom of the stack to the current one.
    pub fn stack(&self) -> &[S] {
        &self.stack
    }

    /// Ends the frame: `entered` and `exited` are cleared.
    pub fn next_frame(&mut self) {
        self.entered = None;
        self.exited = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Test {
        Boot,
        Menu,
        Play,
        Pause,
    }
    impl AppStateKind for Test {}

    #[test]
    fn push_pop_replace() {
        let mut states = AppStates::new(Test::Boot);
        states.replace(Test::Menu);
        assert_eq!(states.stack(), [Test::Menu]);
        states.replace(Test::Play);
        states.push(Test::Pause);
        assert_eq!(states.current(), Some(Test::Pause));
        assert!(states.in_state(Test::Pause) && !states.in_state(Test::Play));
        assert!(states.in_stack(Test::Play));
        assert_eq!(states.pop(), Some(Test::Pause));
        assert_eq!(states.current(), Some(Test::Play));
        assert_eq!(states.pop(), Some(Test::Play));
        assert_eq!(states.pop(), None);
        assert_eq!(states.current(), None);
        states.replace(Test::Menu);
        assert_eq!(states.stack(), [Test::Menu]);
    }

    #[test]
    fn entered_and_exited_last_one_frame() {
        let mut states = AppStates::new(Test::Menu);
        assert_eq!(
            (states.entered(), states.exited()),
            (Some(Test::Menu), None)
        );
        states.next_frame();
        assert_eq!((states.entered(), states.exited()), (None, None));

        states.replace(Test::Play);
        assert_eq!(
            (states.entered(), states.exited()),
            (Some(Test::Play), Some(Test::Menu))
        );
        states.next_frame();

        // Pausing covers play without exiting it, and resuming does not enter it again.
        states.push(Test::Pause);
        assert_eq!(
            (states.entered(), states.exited()),
            (Some(Test::Pause), None)
        );
        states.next_frame();
        states.pop();
        assert_eq!(
            (states.entered(), states.exited()),
            (None, Some(Test::Pause))
        );
        states.next_frame();
        assert_eq!((states.entered(), states.exited()), (None, None));
        assert_eq!(states.current(), Some(Test::Play));
    }
}
