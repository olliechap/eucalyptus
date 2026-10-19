//! Version-control backends for `euc_collab`'s [`VcsProvider`](euc_collab::VcsProvider).
//!
//! v1 has one: [`GitBackend`], which runs the `git` command and, when it is installed, `git lfs`
//! (COLLAB-D5). Running the person's own `git` keeps their configuration, hooks, credential
//! helpers, signing and LFS filters, and adds no library to the engine.

#![forbid(unsafe_code)]

mod git;
pub mod lfs;
pub mod parse;

pub use git::{GitBackend, GitOptions};
