//! Gitlane core: Git logic, independent of the UI shell.

pub mod env;
pub mod git_bin;
pub mod index;
pub mod runner;
#[cfg(any(test, feature = "testutil"))]
pub mod testutil;
pub mod repo;
pub mod tabs;
