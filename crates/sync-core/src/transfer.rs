//! The file's side of a transfer. The server can take long, and meanwhile the host may hold the folder back (a
//! metered network) or its storage may be taken out (Android's cards).

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

/// How much of a file passes between two questions whether to go on.
const ASK_EVERY: usize = 256 * 1024;

/// How much of a file on a removable storage is read or added at once.
const PART: usize = 1 << 20;

/// A reading or writing which ends with an error once `go` says no.
pub(crate) struct While<T, G> {
    inner: T,
    go: G,
    /// Bytes since `go` was asked.
    passed: usize,
}

impl<T, G: Fn() -> bool> While<T, G> {
    pub fn new(inner: T, go: G) -> Self {
        Self {
            inner,
            go,
            passed: ASK_EVERY,
        }
    }

    fn ask(&mut self) -> io::Result<()> {
        if self.passed >= ASK_EVERY {
            if !(self.go)() {
                return Err(io::Error::other("the folder is held back"));
            }
            self.passed = 0;
        }
        Ok(())
    }
}

impl<T: Read, G: Fn() -> bool> Read for While<T, G> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.ask()?;
        let read = self.inner.read(buffer)?;
        self.passed = self.passed.saturating_add(read);
        Ok(read)
    }
}

impl<T: Write, G: Fn() -> bool> Write for While<T, G> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.ask()?;
        let written = self.inner.write(bytes)?;
        self.passed = self.passed.saturating_add(written);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// A file which is open only while a part of it is read or added. Android ends a process which has a file open on a
/// card that is taken out, and a transfer can stand still for long.
pub(crate) struct Parts {
    path: PathBuf,
    /// Where the next part to read begins.
    at: u64,
    /// The part which was read, or which is not added yet.
    held: Vec<u8>,
    /// How much of `held` was given to the reader.
    given: usize,
}

impl Parts {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            at: 0,
            held: Vec::new(),
            given: 0,
        }
    }
}

impl Read for Parts {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.given == self.held.len() {
            let mut file = File::open(&self.path)?;
            file.seek(SeekFrom::Start(self.at))?;
            self.held.clear();
            self.given = 0;
            file.take(PART as u64).read_to_end(&mut self.held)?;
            self.at += self.held.len() as u64;
        }
        let count = buffer.len().min(self.held.len() - self.given);
        buffer[..count].copy_from_slice(&self.held[self.given..self.given + count]);
        self.given += count;
        Ok(count)
    }
}

impl Write for Parts {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.held.extend_from_slice(bytes);
        if self.held.len() >= PART {
            self.flush()?;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.held.is_empty() {
            File::options()
                .append(true)
                .open(&self.path)?
                .write_all(&self.held)?;
            self.held.clear();
        }
        Ok(())
    }
}

/// Where a file which is received is written: the file itself, or one on a removable storage in parts.
pub(crate) enum Sink {
    Held(File),
    Parts(Parts),
}

impl Sink {
    /// `file` is the new, empty file at `path`.
    pub fn new(path: PathBuf, file: File, removable: bool) -> Self {
        if removable {
            Sink::Parts(Parts::new(path))
        } else {
            Sink::Held(file)
        }
    }

    /// The file, with everything written to it.
    pub fn into_file(self) -> io::Result<File> {
        match self {
            Sink::Held(file) => Ok(file),
            Sink::Parts(mut parts) => {
                parts.flush()?;
                File::options().read(true).write(true).open(&parts.path)
            }
        }
    }
}

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self {
            Sink::Held(file) => file.write(bytes),
            Sink::Parts(parts) => parts.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Sink::Held(file) => file.flush(),
            Sink::Parts(parts) => parts.flush(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;

    use super::*;

    fn bytes(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn parts_read_and_add_the_whole_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("large");
        let content = bytes(2 * PART + 12_345);
        File::create(&path).unwrap();
        let mut sink = Sink::new(path.clone(), File::create(&path).unwrap(), true);
        for piece in content.chunks(70_000) {
            sink.write_all(piece).unwrap();
        }
        sink.into_file().unwrap();
        assert_eq!(fs::read(&path).unwrap(), content);

        let mut read = Vec::new();
        Parts::new(path).read_to_end(&mut read).unwrap();
        assert_eq!(read, content);
    }

    #[test]
    fn a_transfer_ends_once_it_is_to_stop() {
        let go = Cell::new(true);
        let content = bytes(4 * ASK_EVERY);
        let mut reader = While::new(content.as_slice(), || go.get());
        let mut buffer = vec![0; ASK_EVERY];
        reader.read_exact(&mut buffer).unwrap();
        go.set(false);
        assert!(reader.read(&mut buffer).is_err());

        let mut writer = While::new(Vec::new(), || go.get());
        assert!(writer.write_all(&content).is_err());
    }
}
