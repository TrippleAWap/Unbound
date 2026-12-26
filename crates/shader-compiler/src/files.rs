//! Files that shaders include.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// FXC rejects a UTF-8 byte-order mark; Unity strips it.
const BYTE_ORDER_MARK: &[u8] = b"\xEF\xBB\xBF";

/// Files, each read once. Share one across the variants of a build, which doesn't expect the files
/// it includes to change under it.
#[derive(Debug, Default)]
pub struct Files(Mutex<HashMap<PathBuf, Slot>>);

/// Empty until the file is read; `None` in it when it can't be.
type Slot = Arc<OnceLock<Option<Arc<File>>>>;

/// A file as it was when first asked for.
#[derive(Debug)]
pub(crate) struct File {
    contents: Vec<u8>,
    hash: OnceLock<[u8; 16]>,
}

impl Files {
    /// The file at `path`; `None` when it can't be read.
    pub(crate) fn get(&self, path: &Path) -> Option<Arc<File>> {
        let slot = {
            let mut slots = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            match slots.get(path) {
                Some(slot) => slot.clone(),
                None => slots.entry(path.to_path_buf()).or_default().clone(),
            }
        };
        let read = || {
            let contents = std::fs::read(path).ok()?;
            Some(Arc::new(File {
                contents,
                hash: OnceLock::new(),
            }))
        };
        slot.get_or_init(read).clone()
    }
}

impl File {
    /// What the compiler gets.
    pub fn source(&self) -> &[u8] {
        let contents = &self.contents[..];
        contents.strip_prefix(BYTE_ORDER_MARK).unwrap_or(contents)
    }

    /// MD4 of the contents.
    pub fn hash(&self) -> [u8; 16] {
        *self
            .hash
            .get_or_init(|| crate::unity::md4(&[&self.contents]))
    }
}
