//! Writes a copy of an original file where the person wants it, and compares it with its checksum.

use std::io::{self, Write};
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use scriptorium_protocol::Chunk;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

/// Why a copy was not saved.
#[derive(Debug, thiserror::Error)]
pub enum CopyError {
    /// The parts do not fit together.
    #[error("a part of the file is not the expected one")]
    Part,
    /// The file is not the one that was downloaded.
    #[error("the checksum is different")]
    Checksum,
    /// The computer cannot write it.
    #[error("the file cannot be written: {0}")]
    File(#[from] io::Error),
}

/// A copy on its way. Until the end it has another name, so a half copy never looks complete.
pub struct FileCopy {
    file: NamedTempFile,
    hash: Sha256,
    written: u64,
    size: u64,
    checksum: String,
}

impl FileCopy {
    /// Starts a copy next to its final place.
    ///
    /// # Errors
    ///
    /// Fails if the folder cannot be written.
    pub fn new(target: &Path, first: &Chunk) -> Result<Self, CopyError> {
        let folder = target.parent().unwrap_or(Path::new("."));
        Ok(Self {
            file: NamedTempFile::new_in(folder)?,
            hash: Sha256::new(),
            written: 0,
            size: first.size,
            checksum: first.checksum.clone(),
        })
    }

    /// Adds the next part. Returns where the one after it starts, or nothing at the end.
    ///
    /// # Errors
    ///
    /// Fails if the part is not the next one, or if the disk is full.
    pub fn add(&mut self, chunk: &Chunk) -> Result<Option<u64>, CopyError> {
        let same = chunk.offset == self.written
            && chunk.size == self.size
            && chunk.checksum == self.checksum;
        if !same {
            return Err(CopyError::Part);
        }
        let data = STANDARD.decode(&chunk.data).map_err(|_| CopyError::Part)?;
        self.written += data.len() as u64;
        // An empty part would never end.
        if self.written > self.size || (data.is_empty() && self.written < self.size) {
            return Err(CopyError::Part);
        }
        self.hash.update(&data);
        self.file.write_all(&data)?;
        Ok((self.written < self.size).then_some(self.written))
    }

    /// Checks the copy and gives it its final name.
    ///
    /// # Errors
    ///
    /// Fails if the checksum is different. Then nothing stays on the disk.
    pub fn finish(self, target: &Path) -> Result<(), CopyError> {
        let checksum = self
            .hash
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        if checksum != self.checksum.to_lowercase() {
            return Err(CopyError::Checksum);
        }
        self.file.as_file().sync_all()?;
        self.file.persist(target).map_err(|error| error.error)?;
        Ok(())
    }
}

/// A name for the copy without anything that means a folder.
pub fn plain_name(name: &str) -> String {
    let plain: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let plain = plain.trim_start_matches('.');
    if plain.is_empty() {
        "original".to_owned()
    } else {
        plain.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(offset: u64, data: &[u8], size: u64) -> Chunk {
        Chunk {
            name: "a".to_owned(),
            offset,
            size,
            // The one of "abcdef".
            checksum: "bef57ec7f53a6d40beb640a780a639c83bc29ac8a9816f1fc6c5c6dcd93c4721".to_owned(),
            data: STANDARD.encode(data),
        }
    }

    #[test]
    fn a_copy_in_parts_is_the_same_file() -> Result<(), CopyError> {
        let folder = tempfile::tempdir()?;
        let target = folder.path().join("copy");
        let first = chunk(0, b"abcd", 6);
        let mut copy = FileCopy::new(&target, &first)?;
        assert_eq!(copy.add(&first)?, Some(4));
        assert_eq!(copy.add(&chunk(4, b"ef", 6))?, None);
        copy.finish(&target)?;
        assert_eq!(std::fs::read(&target)?, b"abcdef");
        Ok(())
    }

    #[test]
    fn a_wrong_copy_leaves_nothing() -> Result<(), CopyError> {
        let folder = tempfile::tempdir()?;
        let target = folder.path().join("copy");
        let first = chunk(0, b"abcdeg", 6);
        let mut copy = FileCopy::new(&target, &first)?;
        assert!(matches!(copy.add(&chunk(1, b"b", 6)), Err(CopyError::Part)));
        assert!(matches!(copy.add(&chunk(0, b"", 6)), Err(CopyError::Part)));
        assert_eq!(copy.add(&first)?, None);
        assert!(matches!(copy.finish(&target), Err(CopyError::Checksum)));
        assert_eq!(std::fs::read_dir(folder.path())?.count(), 0);
        Ok(())
    }

    #[test]
    fn a_name_never_means_a_folder() {
        assert_eq!(plain_name("../../a b.xbrl"), "_.._a_b.xbrl");
        assert_eq!(plain_name("..."), "original");
    }
}
