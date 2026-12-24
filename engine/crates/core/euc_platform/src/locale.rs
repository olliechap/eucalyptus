//! The languages the player asked their system for (UI-36, `reviews/p5/parallel-batching-ruling.md`).
//!
//! With the `window` feature, [`preferred_locales`] reads them through `sys-locale`: the display
//! languages on Windows, the preferred languages on macOS, and `LANGUAGE`, `LC_ALL`,
//! `LC_MESSAGES` and `LANG` on Linux. In a browser it reads the page's `navigator.languages`.
//! `euc_ui` matches the list against a game's string tables when `ui.locale` is empty.

/// The languages the system or the browser prefers, as BCP-47 tags (`pt-BR`), most preferred
/// first and each once. The tags are the system's own and may not be valid. Empty when it names
/// none, and in a build without the `window` feature (a server, a headless run). Each call asks
/// the system again, so call it when settings are applied, not every frame.
pub fn preferred_locales() -> Vec<String> {
    distinct(system())
}

#[cfg(all(feature = "window", not(target_arch = "wasm32")))]
fn system() -> impl Iterator<Item = String> {
    sys_locale::get_locales()
}

#[cfg(target_arch = "wasm32")]
fn system() -> impl Iterator<Item = String> {
    // No window (a worker, or node) means no answer.
    web_sys::window()
        .map(|w| w.navigator())
        .into_iter()
        .flat_map(|n| {
            let mut tags: Vec<String> = n
                .languages()
                .iter()
                .filter_map(|tag| tag.as_string())
                .collect();
            tags.extend(n.language());
            tags
        })
}

#[cfg(not(any(feature = "window", target_arch = "wasm32")))]
fn system() -> impl Iterator<Item = String> {
    std::iter::empty()
}

/// Each tag once, in order, without the POSIX locale (`C`, `POSIX`), which names no language.
fn distinct(tags: impl Iterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in tags {
        let tag = tag.trim();
        if !matches!(tag, "" | "C" | "POSIX") && !out.iter().any(|t| t == tag) {
            out.push(tag.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferred_locales_are_distinct_and_name_a_language() {
        let tags = ["fr-CA", "", "C", "en-GB", "fr-CA", "POSIX", " de "];
        assert_eq!(
            distinct(tags.into_iter().map(String::from)),
            ["fr-CA", "en-GB", "de"]
        );
        assert!(distinct(std::iter::empty()).is_empty());
    }

    #[cfg(not(feature = "window"))]
    #[test]
    fn a_build_without_a_window_has_no_preferred_locales() {
        assert!(preferred_locales().is_empty());
    }

    /// Prints what the process reads, for the test below, which runs it as a child process: a
    /// test must not change the environment of the process its neighbours run in.
    #[cfg(all(feature = "window", target_os = "linux"))]
    #[test]
    #[ignore = "a child process of linux_reads_the_language_variables"]
    fn print_preferred_locales() {
        println!("locales={}", preferred_locales().join(","));
    }

    #[cfg(all(feature = "window", target_os = "linux"))]
    #[test]
    fn linux_reads_the_language_variables() {
        let read = |vars: &[(&str, &str)]| {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args(["--ignored", "--nocapture", "print_preferred_locales"]);
            for name in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
                child.env_remove(name);
            }
            child.envs(vars.iter().copied());
            let out = String::from_utf8(child.output().unwrap().stdout).unwrap();
            let at = out.find("locales=").expect("the child printed its list");
            let list = &out[at + "locales=".len()..];
            list.lines().next().unwrap_or_default().to_string()
        };
        assert_eq!(
            read(&[("LANGUAGE", "pt_BR:fr"), ("LANG", "en_GB.UTF-8")]),
            "pt-BR,fr,en-GB"
        );
        assert_eq!(read(&[("LANG", "C.UTF-8")]), "");
        assert_eq!(read(&[]), "");
    }
}
