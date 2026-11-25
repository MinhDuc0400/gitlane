//! Saved repo tabs and their on-disk persistence.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
pub struct SavedTabs {
    pub paths: Vec<PathBuf>,
    pub active: Option<usize>,
}

/// Missing or invalid file yields the default (empty) state.
pub fn load_tabs(file: &Path) -> SavedTabs {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Write to a temp file in the same directory, then rename over the target.
pub fn save_tabs(file: &Path, tabs: &SavedTabs) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let json = serde_json::to_string_pretty(tabs).map_err(std::io::Error::other)?;
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, file)
}

impl SavedTabs {
    /// Make `root` the active tab, appending it if it isn't open yet. Returns its index.
    pub fn add_or_activate(&mut self, root: PathBuf) -> usize {
        let idx = match self.paths.iter().position(|p| *p == root) {
            Some(i) => i,
            None => {
                self.paths.push(root);
                self.paths.len() - 1
            }
        };
        self.active = Some(idx);
        idx
    }

    pub fn index_of(&self, root: &Path) -> Option<usize> {
        self.paths.iter().position(|p| p == root)
    }

    pub fn close(&mut self, index: usize) {
        if index >= self.paths.len() {
            return;
        }
        self.paths.remove(index);
        self.active = match self.active {
            _ if self.paths.is_empty() => None,
            Some(a) if a > index => Some(a - 1),
            Some(a) if a >= self.paths.len() => Some(self.paths.len() - 1),
            other => other,
        };
    }

    pub fn set_active(&mut self, index: usize) {
        if index < self.paths.len() {
            self.active = Some(index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn add_or_activate_dedupes() {
        let mut t = SavedTabs::default();
        t.add_or_activate(p("/a"));
        t.add_or_activate(p("/b"));
        assert_eq!(t.active, Some(1));
        let i = t.add_or_activate(p("/a"));
        assert_eq!(i, 0);
        assert_eq!(t.paths.len(), 2);
        assert_eq!(t.active, Some(0));
    }

    #[test]
    fn index_of_finds_root() {
        let t = SavedTabs { paths: vec![p("/a"), p("/b")], active: Some(0) };
        assert_eq!(t.index_of(Path::new("/b")), Some(1));
        assert_eq!(t.index_of(Path::new("/c")), None);
    }

    #[test]
    fn close_adjusts_active() {
        let mut t = SavedTabs { paths: vec![p("/a"), p("/b"), p("/c")], active: Some(2) };
        t.close(2);
        assert_eq!(t.active, Some(1));
        t.close(0);
        assert_eq!(t.active, Some(0));
        t.close(0);
        assert_eq!(t.active, None);
        assert!(t.paths.is_empty());
    }

    #[test]
    fn load_missing_or_corrupt_file_gives_default() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load_tabs(&dir.path().join("nope.json")), SavedTabs::default());
        let bad = dir.path().join("bad.json");
        std::fs::write(&bad, "{not json").unwrap();
        assert_eq!(load_tabs(&bad), SavedTabs::default());
    }

    #[test]
    fn save_then_load_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("sub/tabs.json");
        let t = SavedTabs { paths: vec![p("/a"), p("/b")], active: Some(1) };
        save_tabs(&f, &t).unwrap();
        assert_eq!(load_tabs(&f), t);
    }
}
