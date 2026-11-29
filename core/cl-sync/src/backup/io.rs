//! Random-access file adapters for the container traits (unix `pread`/`pwrite`; the core only
//! targets Android, iOS and Linux).
use std::fs::File;
use std::os::unix::fs::FileExt;

use cl_crypto::backup_container::{ByteSink, ByteSource, ContainerError};

fn io(e: std::io::Error) -> ContainerError {
    ContainerError::Io(e.to_string())
}

pub struct FileSource(pub File);

impl ByteSource for FileSource {
    fn size(&self) -> std::result::Result<u64, ContainerError> {
        Ok(self.0.metadata().map_err(io)?.len())
    }
    fn read(&self, offset: u64, len: usize) -> std::result::Result<Vec<u8>, ContainerError> {
        if offset.saturating_add(len as u64) > self.size()? {
            return Err(ContainerError::InvalidInput("Read is out of range".into()));
        }
        let mut buf = vec![0u8; len];
        self.0.read_exact_at(&mut buf, offset).map_err(io)?;
        Ok(buf)
    }
}

/// Appends at the end of the file (`pos` starts at its current length); `write_at` patches
/// bytes already written (the commit slot).
pub struct FileSink {
    pub file: File,
    pos: u64,
}

impl FileSink {
    pub fn new(file: File) -> std::io::Result<Self> {
        let pos = file.metadata()?.len();
        Ok(Self { file, pos })
    }
    pub fn sync(&self) -> std::io::Result<()> {
        self.file.sync_all()
    }
}

impl ByteSink for FileSink {
    fn write(&mut self, bytes: &[u8]) -> std::result::Result<(), ContainerError> {
        self.file.write_all_at(bytes, self.pos).map_err(io)?;
        self.pos += bytes.len() as u64;
        Ok(())
    }
    fn write_at(&mut self, offset: u64, bytes: &[u8]) -> std::result::Result<(), ContainerError> {
        if offset.saturating_add(bytes.len() as u64) > self.pos {
            return Err(ContainerError::InvalidInput("writeAt is out of range".into()));
        }
        self.file.write_all_at(bytes, offset).map_err(io)
    }
}
