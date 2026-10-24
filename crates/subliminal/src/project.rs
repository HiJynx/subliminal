//! The open folder: a lazily expanded tree for the sidebar and a background file index
//! for Goto Anything.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::Instant;

/// Upper bound on indexed files so huge trees can't exhaust memory.
const MAX_INDEXED_FILES: usize = 250_000;

pub struct Project {
    pub root: PathBuf,
    pub files: Vec<String>,
    pub indexing: bool,
    indexed_at: Option<Instant>,
    rx: Option<Receiver<Vec<String>>>,
    folder_excludes: Vec<String>,
    file_excludes: Vec<String>,
}

impl Project {
    pub fn open(root: PathBuf, folder_excludes: &[String], file_excludes: &[String]) -> Self {
        let mut p = Self {
            root,
            files: Vec::new(),
            indexing: false,
            indexed_at: None,
            rx: None,
            folder_excludes: folder_excludes.to_vec(),
            file_excludes: file_excludes.to_vec(),
        };
        p.reindex();
        p
    }

    pub fn name(&self) -> String {
        self.root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.root.display().to_string())
    }

    /// Starts indexing on a background thread; results arrive via [`poll`](Self::poll).
    pub fn reindex(&mut self) {
        let root = self.root.clone();
        let folder_excludes = self.folder_excludes.clone();
        let file_excludes = self.file_excludes.clone();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.indexing = true;
        std::thread::spawn(move || {
            let _ = tx.send(index_files(&root, &folder_excludes, &file_excludes));
        });
    }

    /// Re-indexes if the index is older than `max_age_secs`.
    pub fn refresh_if_stale(&mut self, max_age_secs: u64) {
        if !self.indexing && self.indexed_at.is_none_or(|t| t.elapsed().as_secs() >= max_age_secs) {
            self.reindex();
        }
    }

    /// Collects finished index results. Returns true when new results arrived.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.rx else { return false };
        match rx.try_recv() {
            Ok(files) => {
                self.files = files;
                self.indexing = false;
                self.indexed_at = Some(Instant::now());
                self.rx = None;
                true
            }
            Err(mpsc::TryRecvError::Empty) => false,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.indexing = false;
                self.rx = None;
                false
            }
        }
    }

    /// Directory entries for the sidebar: folders first, then files, alphabetically.
    pub fn children(&self, dir: &Path) -> Vec<(PathBuf, bool)> {
        let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
        let mut out: Vec<(PathBuf, bool)> = entries
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                let is_dir = e.file_type().ok()?.is_dir();
                let name = e.file_name().to_string_lossy().into_owned();
                let excluded = if is_dir {
                    matches_any(&name, &self.folder_excludes)
                } else {
                    matches_any(&name, &self.file_excludes)
                };
                (!excluded).then_some((path, is_dir))
            })
            .collect();
        out.sort_by(|a, b| {
            b.1.cmp(&a.1).then_with(|| {
                let an = a.0.file_name().map(|n| n.to_string_lossy().to_lowercase());
                let bn = b.0.file_name().map(|n| n.to_string_lossy().to_lowercase());
                an.cmp(&bn)
            })
        });
        out
    }
}

fn index_files(root: &Path, folder_excludes: &[String], file_excludes: &[String]) -> Vec<String> {
    let folder_excludes = folder_excludes.to_vec();
    let file_excludes = file_excludes.to_vec();
    let walker = ignore::WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .parents(true)
        .filter_entry(move |e| {
            let name = e.file_name().to_string_lossy();
            let is_dir = e.file_type().is_some_and(|t| t.is_dir());
            if is_dir {
                !matches_any(&name, &folder_excludes)
            } else {
                !matches_any(&name, &file_excludes)
            }
        })
        .build();
    let mut files = Vec::new();
    for entry in walker.flatten() {
        if entry.file_type().is_some_and(|t| t.is_file()) {
            if let Ok(rel) = entry.path().strip_prefix(root) {
                files.push(rel.to_string_lossy().replace('\\', "/"));
            }
            if files.len() >= MAX_INDEXED_FILES {
                break;
            }
        }
    }
    files.sort();
    files
}

/// Matches a file name against simple glob patterns supporting `*` and `?`.
pub fn matches_any(name: &str, patterns: &[String]) -> bool {
    patterns.iter().any(|p| glob_match(p, name))
}

fn glob_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let (mut pi, mut ni) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globbing() {
        assert!(glob_match("*.pyc", "a.pyc"));
        assert!(!glob_match("*.pyc", "a.py"));
        assert!(glob_match("node_modules", "node_modules"));
        assert!(glob_match("te?t*", "test.rs"));
        assert!(!glob_match(".git", ".github"));
    }
}
