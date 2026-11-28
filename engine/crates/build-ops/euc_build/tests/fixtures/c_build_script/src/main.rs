//! Prints the C code's `__FILE__`, so the string is kept in the binary.

use std::ffi::{c_char, CStr};

extern "C" {
    fn where_am_i() -> *const c_char;
}

fn main() {
    // SAFETY: `where_am_i` returns a pointer to a C string literal, which lives as long as the
    // program.
    let file = unsafe { CStr::from_ptr(where_am_i()) };
    println!("{}", file.to_string_lossy());
}
