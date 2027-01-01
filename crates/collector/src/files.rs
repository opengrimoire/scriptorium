//! Files that survive a power cut, and their checksums.

use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::{Error, Result};

/// Ending of a file that is not complete.
pub const PART: &str = "part";

const BUFFER: usize = 64 * 1024;

/// Writes a new file and returns only when it is on the disk. It never replaces a file.
///
/// The content goes to a second name first, so a file with the final name is always complete. `before_name` runs
/// between the two steps, which lets a test or the practice cut the power there.
///
/// # Errors
///
/// Fails if the file exists or cannot be written. The part that was written stays.
pub fn write_new<E: From<Error>>(
    path: &Path,
    content: &[u8],
    before_name: impl FnOnce() -> std::result::Result<(), E>,
) -> std::result::Result<(), E> {
    let folder = path
        .parent()
        .ok_or_else(|| Error::NotFound(format!("the folder of {}", path.display())))?;
    fs::create_dir_all(folder).map_err(Error::at(folder))?;
    if path.exists() {
        return Err(Error::at(path)(io::ErrorKind::AlreadyExists.into()).into());
    }
    let (part, mut file) = new_part(path)?;
    file.write_all(content)
        .and_then(|()| file.sync_all())
        .map_err(Error::at(&part))?;
    drop(file);
    before_name()?;
    fs::rename(&part, path).map_err(Error::at(path))?;
    Ok(sync_folders(folder)?)
}

/// Writes a file that the program can make again, and replaces an older one. The content goes to a second name first,
/// so a file with the final name is always complete.
///
/// # Errors
///
/// Fails if the file cannot be written.
pub fn write_again(path: &Path, content: &[u8]) -> Result<()> {
    let folder = path
        .parent()
        .ok_or_else(|| Error::NotFound(format!("the folder of {}", path.display())))?;
    fs::create_dir_all(folder).map_err(Error::at(folder))?;
    let (part, mut file) = new_part(path)?;
    file.write_all(content)
        .and_then(|()| file.sync_all())
        .map_err(Error::at(&part))?;
    drop(file);
    fs::rename(&part, path).map_err(Error::at(path))?;
    sync_folders(folder)
}

/// A new file that arrives in pieces. It has a second name until it is complete, so a file with the final name is
/// always complete. A part that is not finished stays.
#[derive(Debug)]
pub struct Part {
    path: PathBuf,
    file: File,
    target: PathBuf,
}

impl Part {
    /// Starts the file. It never replaces a file.
    ///
    /// # Errors
    ///
    /// Fails if the file exists, or if its folder cannot be used.
    pub fn new(target: &Path) -> Result<Self> {
        let folder = target
            .parent()
            .ok_or_else(|| Error::NotFound(format!("the folder of {}", target.display())))?;
        fs::create_dir_all(folder).map_err(Error::at(folder))?;
        if target.exists() {
            return Err(Error::at(target)(io::ErrorKind::AlreadyExists.into()));
        }
        let (path, file) = new_part(target)?;
        Ok(Self {
            path,
            file,
            target: target.to_owned(),
        })
    }

    /// Returns the parts that earlier runs left for a file, in the order of their numbers.
    ///
    /// A run that ends between the last piece and the name leaves a complete part. The one who asked for the file
    /// decides whether a part is complete.
    ///
    /// # Errors
    ///
    /// Fails if the folder cannot be read, or if a part cannot be opened.
    pub fn left(target: &Path) -> Result<Vec<Self>> {
        let (Some(folder), Some(name)) = (target.parent(), target.file_name()) else {
            return Ok(Vec::new());
        };
        if !folder.try_exists().map_err(Error::at(folder))? {
            return Ok(Vec::new());
        }
        let mut numbers = Vec::new();
        for entry in fs::read_dir(folder).map_err(Error::at(folder))? {
            let other = entry.map_err(Error::at(folder))?.file_name();
            let number = other.to_str().zip(name.to_str()).and_then(|(other, name)| {
                let number = other.strip_prefix(name)?.strip_prefix('.')?;
                number.strip_suffix(PART)?.strip_suffix('.')?.parse().ok()
            });
            numbers.extend::<Option<u32>>(number);
        }
        numbers.sort_unstable();
        let parts = numbers.into_iter().map(|number| {
            let path = part_path(target, number);
            let file = OpenOptions::new()
                .write(true)
                .open(&path)
                .map_err(Error::at(&path))?;
            Ok(Self {
                path,
                file,
                target: target.to_owned(),
            })
        });
        parts.collect()
    }

    /// Where the pieces are until the file is complete.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The file, to add the next piece.
    pub fn file(&mut self) -> &mut File {
        &mut self.file
    }

    /// Gives the file its name and returns only when it is on the disk. `before_name` runs first.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be written. The part stays.
    pub fn finish(self, before_name: impl FnOnce() -> Result<()>) -> Result<()> {
        self.file.sync_all().map_err(Error::at(&self.path))?;
        drop(self.file);
        before_name()?;
        fs::rename(&self.path, &self.target).map_err(Error::at(&self.target))?;
        match self.target.parent() {
            Some(folder) => sync_folders(folder),
            None => Ok(()),
        }
    }

    /// Ends a file that will not be complete. An empty part is removed. A part with content stays, and this returns
    /// where it is.
    ///
    /// # Errors
    ///
    /// Fails if the part cannot be used.
    pub fn leave(self) -> Result<Option<PathBuf>> {
        let size = self.file.metadata().map_err(Error::at(&self.path))?.len();
        if size == 0 {
            drop(self.file);
            fs::remove_file(&self.path).map_err(Error::at(&self.path))?;
            return Ok(None);
        }
        self.file.sync_all().map_err(Error::at(&self.path))?;
        Ok(Some(self.path))
    }
}

/// Returns the name of a part of a file.
fn part_path(path: &Path, number: u32) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{number}.{PART}"));
    PathBuf::from(name)
}

/// Makes a file for a half written content. An older one can still be there after a power cut, and it stays.
fn new_part(path: &Path) -> Result<(PathBuf, File)> {
    let mut number = 1_u32;
    loop {
        let part = part_path(path, number);
        match OpenOptions::new().write(true).create_new(true).open(&part) {
            Ok(file) => return Ok((part, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && number < u32::MAX => {
                number += 1;
            }
            Err(error) => return Err(Error::at(part)(error)),
        }
    }
}

/// Makes the names in a new folder, and the folder itself, survive a power cut.
#[cfg(unix)]
fn sync_folders(folder: &Path) -> Result<()> {
    // The folder of the company and the folder of the source can be new too.
    for folder in folder.ancestors().take(3) {
        File::open(folder)
            .and_then(|folder| folder.sync_all())
            .map_err(Error::at(folder))?;
    }
    Ok(())
}

/// Windows keeps the names of a folder in its own journal, and cannot open a folder as a file.
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn sync_folders(_: &Path) -> Result<()> {
    Ok(())
}

/// Returns the SHA-256 of some bytes as lowercase hexadecimal digits.
#[must_use]
pub fn sha256(content: &[u8]) -> String {
    digits(&Sha256::digest(content))
}

/// Returns the SHA-256 and the size of a file without holding all of it in memory.
///
/// # Errors
///
/// Fails if the file cannot be read.
pub fn sha256_of(path: &Path) -> Result<(String, u64)> {
    let mut file = File::open(path).map_err(Error::at(path))?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; BUFFER];
    let mut size = 0;
    loop {
        match file.read(&mut buffer).map_err(Error::at(path))? {
            0 => return Ok((digits(&hash.finalize()), size)),
            read => {
                hash.update(&buffer[..read]);
                size += read as u64;
            }
        }
    }
}

fn digits(hash: &[u8]) -> String {
    let mut text = String::new();
    for byte in hash {
        // Writing to a text cannot fail.
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// Returns the number of files and their size, in a folder and those below it.
///
/// # Errors
///
/// Fails if a folder cannot be read.
pub fn measure(folder: &Path) -> Result<(u64, u64)> {
    let mut total = (0, 0);
    for entry in fs::read_dir(folder).map_err(Error::at(folder))? {
        let entry = entry.map_err(Error::at(folder))?;
        let kind = entry.file_type().map_err(Error::at(entry.path()))?;
        if kind.is_dir() {
            let below = measure(&entry.path())?;
            total = (total.0 + below.0, total.1 + below.1);
        } else if kind.is_file() {
            let size = entry.metadata().map_err(Error::at(entry.path()))?.len();
            total = (total.0 + 1, total.1 + size);
        }
    }
    Ok(total)
}

/// Counts the half written files in a folder and those below it that have no complete file beside them.
/// A folder that does not exist has none.
///
/// # Errors
///
/// Fails if a folder cannot be read.
pub fn count_parts(folder: &Path) -> Result<u32> {
    if !folder.exists() {
        return Ok(0);
    }
    let mut count = 0;
    for entry in fs::read_dir(folder).map_err(Error::at(folder))? {
        let path = entry.map_err(Error::at(folder))?.path();
        if path.is_dir() {
            count += count_parts(&path)?;
        } else if path.extension().is_some_and(|ending| ending == PART)
            // The name ends with the number of the try and the ending of a part.
            && !path.with_extension("").with_extension("").exists()
        {
            count += 1;
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_complete_or_has_another_name() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a/b.zip");
        write_new(&path, b"abc", || {
            assert!(!path.exists(), "the name comes after the content");
            Ok::<(), Error>(())
        })
        .unwrap();
        let expected = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(sha256_of(&path).unwrap(), (expected.to_owned(), 3));
        assert_eq!(sha256(b"abc"), expected);
        assert_eq!(count_parts(folder.path()).unwrap(), 0);
        assert!(write_new(&path, b"new", || Ok::<(), Error>(())).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"abc", "nothing replaces a file");
    }

    #[test]
    fn a_half_written_file_stays_and_does_not_stop_the_next_try() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("b.zip");
        fs::write(folder.path().join("b.zip.1.part"), b"a").unwrap();
        assert_eq!(count_parts(folder.path()).unwrap(), 1);
        write_new(&path, b"abc", || Ok::<(), Error>(())).unwrap();
        assert_eq!(
            count_parts(folder.path()).unwrap(),
            0,
            "a later try saved the file"
        );
        assert_eq!(measure(folder.path()).unwrap(), (2, 4));
    }
}
