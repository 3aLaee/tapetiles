use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sha2::{Digest, Sha256};
use tapetiles_core::manifest::Input;

use crate::error::{Error, Result};

/// Input files as they were before the first row was read.
pub(crate) struct Inputs {
    files: Vec<(PathBuf, u64, SystemTime)>,
    /// What the manifest records about them.
    pub recorded: Vec<Input>,
}

impl Inputs {
    pub fn open(paths: &[PathBuf]) -> Result<Self> {
        let mut inputs = Self {
            files: Vec::with_capacity(paths.len()),
            recorded: Vec::with_capacity(paths.len()),
        };
        for path in paths {
            let (bytes, modified) = stamp(path)?;
            let name = path
                .file_name()
                .ok_or_else(|| Error::input(path.display().to_string(), "does not name a file"))?;
            inputs.recorded.push(Input {
                name: name.to_string_lossy().into_owned(),
                sha256: hash_file(path)?,
                bytes,
            });
            inputs.files.push((path.clone(), bytes, modified));
        }
        Ok(inputs)
    }

    /// A file that is still being written would make the recorded checksums wrong.
    pub fn ensure_unchanged(&self) -> Result<()> {
        for (path, bytes, modified) in &self.files {
            if stamp(path)? != (*bytes, *modified) {
                let file = path.display().to_string();
                return Err(Error::input(file, "changed while it was being read"));
            }
        }
        Ok(())
    }
}

fn stamp(path: &Path) -> Result<(u64, SystemTime)> {
    let metadata = path.metadata().map_err(Error::io(path))?;
    let modified = metadata.modified().map_err(Error::io(path))?;
    Ok((metadata.len(), modified))
}

fn hash_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).map_err(Error::io(path))?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 16];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => return Ok(hex(&hash.finalize())),
            Ok(read) => hash.update(&buffer[..read]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(Error::io(path)(error)),
        }
    }
}

/// Lowercase hex, as used for every checksum in the manifest.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
