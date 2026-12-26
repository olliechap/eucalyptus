//! What the engine says when something goes wrong and it goes on: one line each, on stderr, and
//! where the game asked for it too (PLAT-49).
//!
//! A Windows release build has no console, so its stderr goes nowhere. The client therefore keeps
//! the lines in a file in the player's logs folder ([`open_report_file`]), and a game may take
//! each one itself ([`set_report_hook`]), such as for its own crash service. Both are for the
//! whole process, as stderr is.
//!
//! Engine code writes a line with [`crate::report!`], never `eprintln!`, so that no message is
//! lost on the platforms that show no stderr.

use std::fmt;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

/// The most a run's file holds. A message that repeats every frame stops there rather than fill
/// the player's disk.
const MOST_BYTES: u64 = 4 * 1024 * 1024;

/// Takes each line the engine reports ([`set_report_hook`]).
pub type ReportHook = Arc<dyn Fn(&str) + Send + Sync>;

static HOOK: Mutex<Option<ReportHook>> = Mutex::new(None);
static FILE: Mutex<Option<ReportFile>> = Mutex::new(None);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// This run's file, made when its first line comes.
struct ReportFile {
    path: PathBuf,
    header: String,
    file: Option<File>,
    began: Instant,
    written: u64,
    /// It could not be written, or is full.
    closed: bool,
}

impl ReportFile {
    fn new(path: &Path, header: &str) -> Self {
        Self {
            path: path.to_path_buf(),
            header: header.to_string(),
            file: None,
            began: Instant::now(),
            written: 0,
            closed: false,
        }
    }

    fn write(&mut self, line: &str) {
        if self.closed {
            return;
        }
        let text = format!("[{:10.3}] {line}\n", self.began.elapsed().as_secs_f64());
        let full = self.written + text.len() as u64 > MOST_BYTES;
        let text = if full {
            "The log is full; later messages are not kept.\n".to_string()
        } else {
            text
        };
        // Straight to the file, unbuffered: the next thing may be a crash.
        let wrote = self.open().and_then(|file| file.write_all(text.as_bytes()));
        self.written += text.len() as u64;
        self.closed = full || wrote.is_err();
    }

    /// The file, made on first use with the last run's kept beside it.
    fn open(&mut self) -> std::io::Result<&mut File> {
        let file = match self.file.take() {
            Some(file) => file,
            None => {
                if let Some(dir) = self.path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                let mut file = File::create(&self.path)?;
                writeln!(file, "{}", self.header)?;
                file
            }
        };
        Ok(self.file.insert(file))
    }
}

/// Where the last run's file goes: `game.log` becomes `game.previous.log`.
fn previous(path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!("{stem}.previous.log"))
}

/// Keeps this process's reported lines in the file at `path`, each with the seconds since this
/// call, under `header`. The file of the run before is kept beside it as `<name>.previous.log`,
/// and a run that reports nothing writes no file. The first call in a process wins; a later one
/// returns `false` and changes nothing.
///
/// Panics are written too, before the hook that was installed runs.
pub fn open_report_file(path: &Path, header: &str) -> bool {
    {
        let mut file = lock(&FILE);
        if file.is_some() {
            return false;
        }
        // The old file moves away now, so a run with nothing to say leaves no stale one in its
        // place. There may be none, and a run goes on without its log.
        let _ = std::fs::rename(path, previous(path));
        *file = Some(ReportFile::new(path, header));
    }
    let next = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report_unseen(&format!("panic: {info}"));
        next(info);
    }));
    true
}

/// Hands each line the engine reports from now on to `hook`, as well as to stderr and the file.
/// It runs on the thread that reports, whichever that is, so it must be quick. `None` takes the
/// last one away.
pub fn set_report_hook(hook: Option<ReportHook>) {
    *lock(&HOOK) = hook;
}

/// Writes a line to the file and the hook, and not to stderr: for a message its caller prints
/// too, such as the error [`crate::report!`]'s program ends with.
pub fn report_unseen(line: &str) {
    if let Some(file) = &mut *lock(&FILE) {
        file.write(line);
    }
    // Called with no lock held, so a hook may report, or change the hook.
    let hook = lock(&HOOK).clone();
    if let Some(hook) = hook {
        hook(line);
    }
}

/// What [`crate::report!`] calls.
#[doc(hidden)]
pub fn report_line(line: fmt::Arguments<'_>) {
    let line = line.to_string();
    // A process with no console may refuse the write; the file and the hook still get it.
    let _ = writeln!(std::io::stderr(), "{line}");
    report_unseen(&line);
}

/// Reports a problem the engine goes on after, as one line: `report!("terrain: {error}")`. It
/// goes to stderr, and to the run's file and the game's hook where there are any (PLAT-49).
#[macro_export]
macro_rules! report {
    ($($arg:tt)*) => {
        $crate::report_line(::core::format_args!($($arg)*))
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("euc_report_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// PLAT-49: a line reaches the hook and the file; the file starts with its header; a quiet
    /// run writes none, and the run before is kept.
    #[test]
    fn a_reported_line_reaches_the_file_and_the_hook() {
        let dir = dir("both");
        let path = dir.join("game.log");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "last run\n").unwrap();
        assert!(open_report_file(&path, "Game 1.0"));
        assert!(!open_report_file(&dir.join("other.log"), "Other"));
        assert!(!path.exists());
        let kept = std::fs::read_to_string(dir.join("game.previous.log")).unwrap();
        assert_eq!(kept, "last run\n");

        let heard = Arc::new(Mutex::new(Vec::new()));
        let hears = Arc::clone(&heard);
        set_report_hook(Some(Arc::new(move |line| {
            // Other tests of this process may report meanwhile.
            if line.starts_with("plat49") {
                hears.lock().unwrap().push(line.to_string());
            }
        })));
        crate::report!("plat49: {} went wrong", 1 + 1);
        set_report_hook(None);
        crate::report!("plat49: later");
        assert_eq!(*heard.lock().unwrap(), ["plat49: 2 went wrong"]);

        let _ = std::panic::catch_unwind(|| panic!("plat49 broke"));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("Game 1.0\n["), "{text}");
        for line in [
            "] plat49: 2 went wrong\n",
            "] plat49: later\n",
            "plat49 broke",
        ] {
            assert!(text.contains(line), "{line} in {text}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_full_file_says_so_and_stops() {
        let dir = dir("full");
        let mut file = ReportFile::new(&dir.join("game.log"), "Game");
        file.write("first");
        file.written = MOST_BYTES;
        file.write("second");
        file.write("third");
        let text = std::fs::read_to_string(dir.join("game.log")).unwrap();
        assert!(text.contains("] first\n") && text.ends_with("are not kept.\n"));
        assert!(!text.contains("second") && !text.contains("third"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
