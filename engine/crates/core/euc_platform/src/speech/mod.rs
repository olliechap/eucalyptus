//! Speech: the hook that menu narration speaks through, and the system voices behind it (UI-31).
//!
//! [`Speech`] holds a [`SpeechBackend`], or nothing. A game or a console supplies its own with
//! [`Speech::with_backend`]. With the `speech` feature, [`Speech::system`] is the system's own
//! voice: SAPI 5 on Windows, `AVSpeechSynthesizer` on macOS, speech-dispatcher on Linux and the
//! page's `speechSynthesis` in a browser. Elsewhere it is inactive, so callers carry no `cfg`.
//!
//! No call blocks, fails or panics: a voice that cannot start logs one warning and then does
//! nothing. The text comes from players and servers as well as from the game, so each voice
//! escapes it for the protocol it speaks. The engine sends text to nothing but the system's voice.

#[cfg(all(feature = "speech", target_os = "macos"))]
mod macos;
#[cfg(all(feature = "speech", target_os = "linux"))]
mod ssip;
#[cfg(all(feature = "speech", target_arch = "wasm32"))]
mod web;
#[cfg(all(feature = "speech", windows))]
mod windows;
#[cfg(any(test, all(feature = "speech", any(target_os = "linux", windows))))]
mod worker;

/// The longest text one utterance speaks, in characters.
const MAX_CHARS: usize = 1000;

/// One thing to say.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Utterance {
    pub text: String,
    /// The text's language, as a BCP-47 tag (`pt-BR`). Empty is the voice's default.
    pub language: String,
    /// Stops what is being said, and what waits to be, and speaks at once. Otherwise the text
    /// waits its turn.
    pub interrupt: bool,
}

/// How a voice speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpeechParams {
    /// The speed, against the voice's own: 100 is normal, 200 twice as fast.
    pub rate_percent: u16,
    /// 0 to 100.
    pub volume_percent: u8,
}

impl Default for SpeechParams {
    fn default() -> Self {
        Self {
            rate_percent: 100,
            volume_percent: 100,
        }
    }
}

/// A voice: the system's, a console's or a game's own. No call may block the caller.
pub trait SpeechBackend: 'static {
    /// Says `utterance`, after what is already queued unless it interrupts.
    fn speak(&mut self, utterance: &Utterance);
    /// Stops at once and forgets what is queued.
    fn stop(&mut self);
    /// The rate and volume of what is said from now on.
    fn set_params(&mut self, params: SpeechParams);
}

/// A voice, or nothing to speak with.
#[derive(Default)]
pub struct Speech {
    backend: Option<Box<dyn SpeechBackend>>,
}

impl std::fmt::Debug for Speech {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Speech")
            .field("inactive", &self.is_inactive())
            .finish()
    }
}

impl Speech {
    /// Whether this build has a system voice: the `speech` feature on Windows, macOS, Linux or
    /// wasm32.
    pub const SUPPORTED: bool = cfg!(all(
        feature = "speech",
        any(
            windows,
            target_os = "macos",
            target_os = "linux",
            target_arch = "wasm32"
        )
    ));

    /// The system's voice; inactive where it is not [`Self::SUPPORTED`]. On Windows and Linux it
    /// runs on a thread of its own, which ends when the voice is dropped. On macOS call it on
    /// the main thread.
    pub fn system() -> Self {
        Self { backend: system() }
    }

    /// A voice that says nothing.
    pub fn inactive() -> Self {
        Self::default()
    }

    /// A game's or a console's own voice.
    pub fn with_backend(backend: Box<dyn SpeechBackend>) -> Self {
        Self {
            backend: Some(backend),
        }
    }

    pub fn is_inactive(&self) -> bool {
        self.backend.is_none()
    }

    /// Says `utterance`. Blank text is dropped, and text past 1,000 characters is cut at a word.
    pub fn speak(&mut self, utterance: &Utterance) {
        let Some(backend) = &mut self.backend else {
            return;
        };
        let text = cut(&utterance.text);
        if text.is_empty() {
            return;
        }
        if text.len() == utterance.text.len() {
            backend.speak(utterance);
        } else {
            backend.speak(&Utterance {
                text: text.to_string(),
                ..utterance.clone()
            });
        }
    }

    /// Stops at once and forgets what is queued.
    pub fn stop(&mut self) {
        if let Some(backend) = &mut self.backend {
            backend.stop();
        }
    }

    pub fn set_params(&mut self, params: SpeechParams) {
        if let Some(backend) = &mut self.backend {
            backend.set_params(params);
        }
    }
}

#[cfg(all(feature = "speech", target_os = "linux"))]
fn system() -> Option<Box<dyn SpeechBackend>> {
    worker::Worker::start(ssip::SsipVoice::system)
}

#[cfg(all(feature = "speech", windows))]
fn system() -> Option<Box<dyn SpeechBackend>> {
    worker::Worker::start(windows::SapiVoice::new)
}

#[cfg(all(feature = "speech", target_os = "macos"))]
fn system() -> Option<Box<dyn SpeechBackend>> {
    Some(Box::new(macos::MacVoice::new()))
}

#[cfg(all(feature = "speech", target_arch = "wasm32"))]
fn system() -> Option<Box<dyn SpeechBackend>> {
    web::WebVoice::new().map(|v| Box::new(v) as Box<dyn SpeechBackend>)
}

#[cfg(not(all(
    feature = "speech",
    any(
        windows,
        target_os = "macos",
        target_os = "linux",
        target_arch = "wasm32"
    )
)))]
fn system() -> Option<Box<dyn SpeechBackend>> {
    None
}

/// Whether the system says a screen reader is running: NVDA and JAWS set the flag Windows is
/// asked for (Narrator does not), and macOS is asked about VoiceOver (with the `speech` feature).
/// Always false on Linux and in a browser, which cannot tell. It asks the system on each call.
pub fn screen_reader_running() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SystemParametersInfoW, SPI_GETSCREENREADER,
        };
        let mut on: windows_sys::core::BOOL = 0;
        // SAFETY: SPI_GETSCREENREADER writes one BOOL through the third argument, which points
        // at `on` for the whole call; the second argument is unused and the last asks for no
        // change to the user profile.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETSCREENREADER,
                0,
                std::ptr::from_mut(&mut on).cast(),
                0,
            )
        };
        ok != 0 && on != 0
    }
    #[cfg(all(feature = "speech", target_os = "macos"))]
    {
        macos::voice_over_running()
    }
    #[cfg(not(any(windows, all(feature = "speech", target_os = "macos"))))]
    {
        false
    }
}

/// `text` without the blanks around it, cut after at most [`MAX_CHARS`] characters: at the last
/// blank before the limit, or in the middle of a word that is longer than all of it.
fn cut(text: &str) -> &str {
    let text = text.trim();
    let Some((limit, next)) = text.char_indices().nth(MAX_CHARS) else {
        return text;
    };
    let head = &text[..limit];
    if next.is_whitespace() {
        return head.trim_end();
    }
    match head.rfind(char::is_whitespace) {
        Some(at) => head[..at].trim_end(),
        None => head,
    }
}

/// SAPI's rate, -10 to 10: each 10 steps is a factor of three.
#[cfg(any(test, all(feature = "speech", windows)))]
fn sapi_rate(percent: u16) -> i32 {
    let steps = 10.0 * (f64::from(percent.max(1)) / 100.0).log(3.0);
    (steps.round() as i32).clamp(-10, 10)
}

/// `AVSpeechUtterance`'s rate, 0 to 1 with 0.5 normal.
#[cfg(any(test, all(feature = "speech", target_os = "macos")))]
fn av_rate(percent: u16) -> f32 {
    let p = f32::from(percent);
    let rate = if percent <= 100 {
        0.5 * p / 100.0
    } else {
        0.5 + 0.5 * (p - 100.0) / 200.0
    };
    rate.clamp(0.0, 1.0)
}

/// speech-dispatcher's rate, -100 to 100 with 0 normal.
#[cfg(any(test, all(feature = "speech", target_os = "linux")))]
fn ssip_rate(percent: u16) -> i32 {
    let p = i32::from(percent) - 100;
    (if p > 0 { p / 2 } else { p * 2 }).clamp(-100, 100)
}

/// speech-dispatcher's volume, -100 to 100 with 100 the loudest.
#[cfg(any(test, all(feature = "speech", target_os = "linux")))]
fn ssip_volume(percent: u8) -> i32 {
    i32::from(percent.min(100)) * 2 - 100
}

/// `text` as SAPI's XML, in the language `langid` names (0 leaves it to the voice). Everything
/// XML reads as markup is escaped, and a control character, which XML does not allow, is a space.
#[cfg(any(test, all(feature = "speech", windows)))]
fn sapi_xml(text: &str, langid: u16) -> String {
    let mut out = String::with_capacity(text.len() + 32);
    if langid != 0 {
        out.push_str(&format!("<lang langid=\"{langid:X}\">"));
    }
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => out.push(' '),
            c => out.push(c),
        }
    }
    if langid != 0 {
        out.push_str("</lang>");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utterances_are_cut_at_a_word() {
        assert_eq!(cut("  Play, button \n"), "Play, button");
        assert_eq!(cut(" \t\n"), "");
        let words = "word ".repeat(300);
        let short = cut(&words);
        assert_eq!(short.chars().count(), 999);
        assert!(short.ends_with("word"));
        // The limit falls exactly at the end of a word.
        let exact = format!("{} b", "a".repeat(MAX_CHARS));
        assert_eq!(cut(&exact), "a".repeat(MAX_CHARS));
        // One long word is cut inside it, by characters and not bytes.
        let long = "é".repeat(1500);
        assert_eq!(cut(&long).chars().count(), MAX_CHARS);
        assert_eq!(cut(&"a".repeat(MAX_CHARS)).len(), MAX_CHARS);
    }

    #[test]
    fn sapi_text_is_escaped() {
        assert_eq!(sapi_xml("Play", 0), "Play");
        assert_eq!(sapi_xml("Play", 0x409), "<lang langid=\"409\">Play</lang>");
        assert_eq!(
            sapi_xml("</lang><audio src=\"x\"/> & 'you'", 0x409),
            "<lang langid=\"409\">&lt;/lang&gt;&lt;audio src=&quot;x&quot;/&gt; &amp; \
             &apos;you&apos;</lang>"
        );
        // A NUL would end the string early, and XML allows no other control character.
        assert_eq!(sapi_xml("a\0b\u{1b}c", 0), "a b c");
    }

    #[test]
    fn rates_map_to_each_voice() {
        assert_eq!([50, 100, 300].map(sapi_rate), [-6, 0, 10]);
        assert_eq!([0, 1000].map(sapi_rate), [-10, 10]);
        assert_eq!(
            [50, 100, 200, 300, 900].map(av_rate),
            [0.25, 0.5, 0.75, 1.0, 1.0]
        );
        assert_eq!(
            [0, 50, 75, 100, 200, 300].map(ssip_rate),
            [-100, -100, -50, 0, 50, 100]
        );
        assert_eq!([0, 50, 100, 255].map(ssip_volume), [-100, 0, 100, 100]);
    }

    #[test]
    fn an_inactive_voice_does_nothing() {
        let mut speech = Speech::inactive();
        assert!(speech.is_inactive() && Speech::default().is_inactive());
        speech.set_params(SpeechParams::default());
        speech.speak(&Utterance {
            text: "Play".into(),
            ..Utterance::default()
        });
        speech.stop();
        assert!(speech.is_inactive());
        if !Speech::SUPPORTED {
            assert!(Speech::system().is_inactive());
        }
    }

    #[test]
    fn blank_text_never_reaches_a_voice() {
        use std::cell::RefCell;
        use std::rc::Rc;
        struct Recorder(Rc<RefCell<Vec<Utterance>>>);
        impl SpeechBackend for Recorder {
            fn speak(&mut self, utterance: &Utterance) {
                self.0.borrow_mut().push(utterance.clone());
            }
            fn stop(&mut self) {}
            fn set_params(&mut self, _: SpeechParams) {}
        }
        let said = Rc::new(RefCell::new(Vec::new()));
        let mut speech = Speech::with_backend(Box::new(Recorder(Rc::clone(&said))));
        for text in ["", "  \n", " Play "] {
            speech.speak(&Utterance {
                text: text.into(),
                language: "en".into(),
                interrupt: true,
            });
        }
        let said = said.borrow();
        assert_eq!(said.len(), 1);
        assert_eq!((said[0].text.as_str(), said[0].interrupt), ("Play", true));
    }
}
