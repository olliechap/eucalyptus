//! Menu narration in the client (UI-31): the `ui.narration*` settings, what the narrator says of
//! the game's UI, and the voice that says it.

use euc_platform::speech::{Speech, SpeechParams};
use euc_reflect::settings::SettingValue;
use euc_ui::{MenuNarrator, UiTree, NARRATION_KEY, NARRATION_RATE_KEY, NARRATION_VOLUME_KEY};

/// The narrator and its voice. With `ui.narration` off there is no system voice and no tree is
/// read.
pub(crate) struct Narration {
    on: bool,
    narrator: MenuNarrator,
    /// Inactive until narration is on, unless the game gave its own.
    speech: Speech,
    /// The game's own voice ([`crate::Client::set_speech`]), kept while narration is off.
    own: bool,
    /// Whether narration may open the system's voice: not offscreen or headless.
    system: bool,
    screen_reader_running: fn() -> bool,
}

impl Narration {
    pub(crate) fn new(system: bool) -> Self {
        Self {
            on: false,
            narrator: MenuNarrator::new(),
            speech: Speech::inactive(),
            own: false,
            system,
            screen_reader_running: euc_platform::speech::screen_reader_running,
        }
    }

    /// Reads the settings: turning narration on opens the voice and says the open screen, and
    /// turning it off stops and closes it.
    pub(crate) fn apply(&mut self, get: &dyn Fn(&str) -> Option<SettingValue>) {
        let number = |key: &str| get(key).and_then(|v| v.as_f64()).unwrap_or(100.0);
        let on = get(NARRATION_KEY)
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if on && !self.on {
            if !self.own && self.system {
                self.speech = Speech::system();
            }
            self.narrator.reset();
        } else if !on && self.on {
            self.speech.stop();
            if !self.own {
                self.speech = Speech::inactive();
            }
        }
        self.on = on;
        if on {
            self.speech.set_params(SpeechParams {
                rate_percent: number(NARRATION_RATE_KEY).clamp(50.0, 300.0) as u16,
                volume_percent: number(NARRATION_VOLUME_KEY).clamp(0.0, 100.0) as u8,
            });
        }
    }

    /// Speaks through `speech` from now on, in place of the system's voice.
    pub(crate) fn set_speech(
        &mut self,
        speech: Speech,
        get: &dyn Fn(&str) -> Option<SettingValue>,
    ) {
        self.speech.stop();
        self.speech = speech;
        self.own = true;
        // The new voice gets the speed and volume, and says the screen the old one had begun.
        self.narrator.reset();
        self.apply(get);
    }

    /// Says what changed in `ui`. A screen reader that is running reads it instead.
    pub(crate) fn update(&mut self, ui: &UiTree) {
        if !self.on {
            return;
        }
        let said = self.narrator.update(ui);
        if said.is_empty() {
            return;
        }
        if (self.screen_reader_running)() {
            self.speech.stop();
            return;
        }
        for utterance in &said {
            self.speech.speak(utterance);
        }
    }

    /// Stops what is being said: the window lost focus.
    pub(crate) fn stop(&mut self) {
        if self.on {
            self.speech.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use euc_platform::speech::{SpeechBackend, Utterance};
    use euc_ui::{
        A11yLive, ReactiveCx, ScreenLayer, TextSource, UiFrameInput, UiRootDesc, UiTree, Widget,
    };

    use super::*;

    /// A voice that writes down what it is asked.
    struct Recorder(Rc<RefCell<Vec<String>>>);

    impl SpeechBackend for Recorder {
        fn speak(&mut self, utterance: &Utterance) {
            self.0.borrow_mut().push(utterance.text.clone());
        }
        fn stop(&mut self) {
            self.0.borrow_mut().push("(stop)".into());
        }
        fn set_params(&mut self, params: SpeechParams) {
            self.0.borrow_mut().push(format!(
                "(rate {}, volume {})",
                params.rate_percent, params.volume_percent
            ));
        }
    }

    type Said = Rc<RefCell<Vec<String>>>;

    fn recorder() -> (Speech, Said) {
        let said = Said::default();
        let speech = Speech::with_backend(Box::new(Recorder(Rc::clone(&said))));
        (speech, said)
    }

    fn take(said: &Said) -> Vec<String> {
        std::mem::take(&mut said.borrow_mut())
    }

    fn off(_: &str) -> Option<SettingValue> {
        None
    }

    fn on(key: &str) -> Option<SettingValue> {
        match key {
            NARRATION_KEY => Some(SettingValue::Bool(true)),
            NARRATION_RATE_KEY => Some(SettingValue::Int(150)),
            NARRATION_VOLUME_KEY => Some(SettingValue::Int(60)),
            _ => None,
        }
    }

    /// A modal named "Paused", which narration reads with no focus.
    fn paused() -> UiTree {
        let mut ui = UiTree::new(UiRootDesc::default());
        let (_, screen) = ui.push_screen(ScreenLayer::Modal);
        ui.set_a11y_label(screen, Some(TextSource::Raw("Paused".into())));
        ui.update(&mut ReactiveCx::new(), &UiFrameInput::default());
        ui
    }

    fn narration() -> Narration {
        Narration {
            screen_reader_running: || false,
            ..Narration::new(false)
        }
    }

    #[test]
    fn narration_setting_reaches_the_voice() {
        let ui = paused();
        let mut narration = narration();
        let (speech, said) = recorder();
        narration.set_speech(speech, &off);
        narration.update(&ui);
        narration.stop();
        assert_eq!(take(&said), [""; 0], "off by default");
        narration.apply(&on);
        narration.update(&ui);
        narration.update(&ui);
        assert_eq!(take(&said), ["(rate 150, volume 60)", "Paused"]);
        // The window loses focus.
        narration.stop();
        assert_eq!(take(&said), ["(stop)"]);
        // Off stops it, and on again says the screen that is open.
        narration.apply(&off);
        narration.update(&ui);
        assert_eq!(take(&said), ["(stop)"]);
        narration.apply(&on);
        narration.update(&ui);
        assert_eq!(take(&said), ["(rate 150, volume 60)", "Paused"]);
    }

    #[test]
    fn a_running_screen_reader_silences_narration() {
        let ui = paused();
        let mut narration = Narration {
            screen_reader_running: || true,
            ..narration()
        };
        let (speech, said) = recorder();
        narration.set_speech(speech, &on);
        take(&said);
        narration.update(&ui);
        assert_eq!(take(&said), ["(stop)"]);
        // It is asked only when there is something to say.
        narration.screen_reader_running = || panic!("asked with nothing to say");
        narration.update(&ui);
        assert_eq!(take(&said), [""; 0]);
    }

    /// Counts how often the accessibility tree reads it.
    struct Counted(Rc<Cell<u32>>);

    impl Widget for Counted {
        fn type_name(&self) -> &'static str {
            "Counted"
        }
        fn live(&self) -> A11yLive {
            self.0.set(self.0.get() + 1);
            A11yLive::Off
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }

    #[test]
    fn narration_off_builds_no_tree() {
        let mut ui = paused();
        let reads = Rc::new(Cell::new(0));
        let screen = ui.find("Screen")[0];
        ui.insert(screen, Counted(Rc::clone(&reads))).unwrap();
        let mut narration = narration();
        let (speech, said) = recorder();
        narration.set_speech(speech, &off);
        narration.update(&ui);
        assert_eq!((reads.get(), take(&said).len()), (0, 0));
        narration.apply(&on);
        narration.update(&ui);
        assert_eq!(reads.get(), 1);
    }

    #[test]
    fn narration_makes_no_system_voice_offscreen() {
        let mut narration = narration();
        narration.apply(&on);
        assert!(narration.speech.is_inactive());
        narration.update(&paused());
    }
}
