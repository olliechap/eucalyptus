//! Windows' voice: SAPI 5, on the `euc-speech` thread. COM runs multithreaded here, which
//! winit's thread, a single-threaded apartment, could not.

use windows::core::{Result, PCWSTR};
use windows::Win32::Media::Speech::{
    ISpVoice, SpVoice, SPF_ASYNC, SPF_IS_XML, SPF_PURGEBEFORESPEAK,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows_sys::Win32::Globalization::LocaleNameToLCID;

use super::worker::Voice;
use super::{sapi_rate, sapi_xml, SpeechParams, Utterance};

/// The id Windows gives a locale it has no number for.
const LOCALE_CUSTOM_UNSPECIFIED: u32 = 0x1000;

pub(super) struct SapiVoice {
    /// `None` when SAPI has no voice here. Released before `_com`: fields drop in order.
    voice: Option<ISpVoice>,
    _com: Com,
    warned: bool,
}

/// COM, initialised on this thread until it is dropped.
struct Com(bool);

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful `CoInitializeEx` of `SapiVoice::new` on the same
            // thread (the voice never leaves the thread that made it), after the voice, the one
            // COM object made on it, has been released.
            unsafe { CoUninitialize() };
        }
    }
}

impl SapiVoice {
    /// The default voice on the default device. Call it on the thread that speaks.
    pub(super) fn new() -> Self {
        // SAFETY: the thread is `euc-speech`, which nothing else has initialised COM on; the
        // reserved argument is null.
        let com = Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok());
        // SAFETY: COM is initialised on this thread (when it is not, the call fails); `SpVoice`
        // is the class id of an object that implements `ISpVoice`.
        let voice = unsafe { CoCreateInstance::<_, ISpVoice>(&SpVoice, None, CLSCTX_ALL) };
        let mut out = Self {
            voice: None,
            _com: com,
            warned: false,
        };
        match voice {
            Ok(voice) => out.voice = Some(voice),
            Err(err) => out.warn(&err),
        }
        out
    }

    /// Logs the first failure, and only that one.
    fn warn(&mut self, err: &windows::core::Error) {
        if !std::mem::replace(&mut self.warned, true) {
            crate::report!("speech: SAPI: {err}; menus are not narrated");
        }
    }

    /// Queues `xml`, or with `purge` stops everything and says it at once.
    fn send(&mut self, xml: &str, purge: bool) {
        let Some(voice) = &self.voice else {
            return;
        };
        let mut flags = (SPF_ASYNC.0 | SPF_IS_XML.0) as u32;
        if purge {
            flags |= SPF_PURGEBEFORESPEAK.0 as u32;
        }
        let wide: Vec<u16> = xml.encode_utf16().chain([0]).collect();
        // SAFETY: `wide` is a NUL-terminated UTF-16 string that lives through the call, and SAPI
        // copies it before an asynchronous `Speak` returns; no stream number is asked for.
        let spoken: Result<()> = unsafe { voice.Speak(PCWSTR(wide.as_ptr()), flags, None) };
        if let Err(err) = spoken {
            self.warn(&err);
        }
    }
}

impl Voice for SapiVoice {
    fn speak(&mut self, utterance: &Utterance) {
        let xml = sapi_xml(&utterance.text, langid(&utterance.language));
        self.send(&xml, utterance.interrupt);
    }

    fn stop(&mut self) {
        self.send("", true);
    }

    fn set_params(&mut self, params: SpeechParams) {
        let Some(voice) = &self.voice else {
            return;
        };
        // SAFETY: plain calls on a live interface, with values in the ranges SAPI documents:
        // -10 to 10 and 0 to 100.
        let set = unsafe {
            voice
                .SetRate(sapi_rate(params.rate_percent))
                .and_then(|()| voice.SetVolume(u16::from(params.volume_percent.min(100))))
        };
        if let Err(err) = set {
            self.warn(&err);
        }
    }
}

/// The Windows language id of a language tag; 0 when Windows has none.
fn langid(language: &str) -> u16 {
    if language.is_empty() {
        return 0;
    }
    let wide: Vec<u16> = language.encode_utf16().chain([0]).collect();
    // SAFETY: `wide` is a NUL-terminated UTF-16 string that lives through the call.
    match unsafe { LocaleNameToLCID(wide.as_ptr(), 0) } {
        LOCALE_CUSTOM_UNSPECIFIED => 0,
        lcid => (lcid & 0xffff) as u16,
    }
}
