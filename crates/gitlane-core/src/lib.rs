//! Gitlane core: Git logic, independent of the UI shell.

pub mod branch;
pub mod conflicts;
pub mod diff;
pub mod diff_parse;
pub mod editor;
pub mod env;
pub mod external;
pub mod filehist;
pub mod git_bin;
pub mod history;
pub mod index;
pub mod layout;
pub mod ops;
pub mod patch;
pub mod rebase;
pub mod refs;
pub mod remote;
pub mod repo;
pub mod runner;
pub mod status;
pub mod sys;
pub mod tabs;
pub mod view;
pub mod watch;
pub mod wip;
#[cfg(any(test, feature = "testutil"))]
pub mod testutil;
