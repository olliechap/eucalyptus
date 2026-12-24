//! The browser's voice: the page's `speechSynthesis`. A browser lets a page speak only once the
//! player has clicked or pressed a key; what is said before that is dropped without an error.

use web_sys::{SpeechSynthesis, SpeechSynthesisUtterance, SpeechSynthesisVoice};

use super::{SpeechBackend, SpeechParams, Utterance};

pub(super) struct WebVoice {
    synthesis: SpeechSynthesis,
    params: SpeechParams,
}

impl WebVoice {
    /// `None`, with a warning, when the page has no speech.
    pub(super) fn new() -> Option<Self> {
        // `window.speechSynthesis` is undefined in a browser without it, which the binding would
        // hand back as if it were an object.
        let synthesis = web_sys::window()
            .and_then(|w| w.speech_synthesis().ok())
            .filter(|s| !AsRef::<wasm_bindgen::JsValue>::as_ref(s).is_undefined());
        if synthesis.is_none() {
            web_sys::console::warn_1(
                &"speech: the page has no speechSynthesis; menus are not narrated".into(),
            );
        }
        Some(Self {
            synthesis: synthesis?,
            params: SpeechParams::default(),
        })
    }

    /// The first voice that speaks `language` on the player's own machine: some of a browser's
    /// voices are a remote service, which would be sent the text. The exact tag comes before
    /// another region's.
    fn local_voice(&self, language: &str) -> Option<SpeechSynthesisVoice> {
        let local: Vec<SpeechSynthesisVoice> = self
            .synthesis
            .get_voices()
            .iter()
            .map(wasm_bindgen::JsCast::unchecked_into::<SpeechSynthesisVoice>)
            .filter(SpeechSynthesisVoice::local_service)
            .collect();
        let main = |tag: &str| tag.split(['-', '_']).next().map(str::to_ascii_lowercase);
        let exact = local
            .iter()
            .find(|v| v.lang().replace('_', "-").eq_ignore_ascii_case(language));
        exact
            .or_else(|| local.iter().find(|v| main(&v.lang()) == main(language)))
            .cloned()
    }
}

impl SpeechBackend for WebVoice {
    fn speak(&mut self, utterance: &Utterance) {
        if utterance.interrupt {
            self.synthesis.cancel();
        }
        let Ok(said) = SpeechSynthesisUtterance::new_with_text(&utterance.text) else {
            return;
        };
        if !utterance.language.is_empty() {
            said.set_lang(&utterance.language);
            if let Some(voice) = self.local_voice(&utterance.language) {
                said.set_voice(Some(&voice));
            }
        }
        said.set_rate(f32::from(self.params.rate_percent) / 100.0);
        said.set_volume(f32::from(self.params.volume_percent.min(100)) / 100.0);
        self.synthesis.speak(&said);
    }

    fn stop(&mut self) {
        self.synthesis.cancel();
    }

    fn set_params(&mut self, params: SpeechParams) {
        self.params = params;
    }
}

impl Drop for WebVoice {
    fn drop(&mut self) {
        self.synthesis.cancel();
    }
}
