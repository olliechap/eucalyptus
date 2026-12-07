//! `euc-keycopy SRC DST [SRC DST ...]`: copies each source to a new 0600 target (PKG-16). The
//! rules are `euc_keycopy`'s. Exit status 0 when every pair was copied, 1 on the first refusal
//! or failure, 2 on a malformed argument list.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let pairs = match euc_keycopy::pairs(&args) {
        Ok(pairs) => pairs,
        Err(usage) => {
            eprintln!("{usage}");
            return ExitCode::from(2);
        }
    };
    match euc_keycopy::copy_all(&pairs) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("euc-keycopy: {e}");
            ExitCode::from(1)
        }
    }
}
