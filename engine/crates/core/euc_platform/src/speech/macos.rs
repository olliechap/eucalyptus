//! macOS's voice: `AVSpeechSynthesizer`, on the main thread, where every call returns at once.

use objc2::rc::Retained;
use objc2_app_kit::NSWorkspace;
use objc2_avf_audio::{
    AVSpeechBoundary, AVSpeechSynthesisVoice, AVSpeechSynthesizer, AVSpeechUtterance,
};
use objc2_foundation::NSString;

use super::{av_rate, SpeechBackend, SpeechParams, Utterance};

pub(super) struct MacVoice {
    synthesizer: Retained<AVSpeechSynthesizer>,
    params: SpeechParams,
}

impl MacVoice {
    pub(super) fn new() -> Self {
        Self {
            // SAFETY: `new` takes no argument and gives an owned object.
            synthesizer: unsafe { AVSpeechSynthesizer::new() },
            params: SpeechParams::default(),
        }
    }
}

impl SpeechBackend for MacVoice {
    fn speak(&mut self, utterance: &Utterance) {
        if utterance.interrupt {
            self.stop();
        }
        let volume = f32::from(self.params.volume_percent.min(100)) / 100.0;
        // SAFETY: each object is owned here and made on this thread; the string is plain text to
        // the synthesizer, not markup; the rate and volume are in 0 to 1, their documented
        // ranges; the synthesizer keeps the utterance until it has said it.
        unsafe {
            let said =
                AVSpeechUtterance::speechUtteranceWithString(&NSString::from_str(&utterance.text));
            // The system's default voice when none speaks the language.
            let voice = (!utterance.language.is_empty())
                .then(|| NSString::from_str(&utterance.language))
                .and_then(|tag| AVSpeechSynthesisVoice::voiceWithLanguage(Some(&tag)));
            said.setVoice(voice.as_deref());
            said.setRate(av_rate(self.params.rate_percent));
            said.setVolume(volume);
            self.synthesizer.speakUtterance(&said);
        }
    }

    fn stop(&mut self) {
        // SAFETY: a plain call on a live object; it answers whether anything was being said.
        unsafe {
            self.synthesizer
                .stopSpeakingAtBoundary(AVSpeechBoundary::Immediate);
        }
    }

    fn set_params(&mut self, params: SpeechParams) {
        self.params = params;
    }
}

impl Drop for MacVoice {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Whether VoiceOver is on.
pub(super) fn voice_over_running() -> bool {
    NSWorkspace::sharedWorkspace().isVoiceOverEnabled()
}
