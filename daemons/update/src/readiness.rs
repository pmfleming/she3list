//! Atomic public display projection, separate from private deployment authority.
use std::{io::Read, path::Path};

use anyhow::{Context, Result, ensure};
use shelllist_update_status::{Candidate, FILE_NAME, MAX_BYTES, Readiness};

/// Caller holds the worker's deployment/state locks. Invalidation must succeed
/// before removing artifacts; publication happens only after private ready state
/// and the candidate are complete. Preserve legacy files for older bar readers.
pub fn publish(directory: &Path, candidate: Option<Candidate>) -> Result<Readiness> {
    crate::fs::private_directory(directory)?;
    let path = directory.join(FILE_NAME);
    let previous = if crate::fs::optional_metadata(&path)?.is_some() {
        let mut bytes = Vec::new();
        crate::fs::open_regular(&path)?
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        Readiness::decode(&bytes)?.generation
    } else {
        0
    };
    let generation = previous
        .checked_add(1)
        .context("Update readiness generation exhausted")?;
    if let Some(candidate) = &candidate {
        ensure!(
            crate::transaction::is_switchable(&candidate.system),
            "Public update candidate is not switchable"
        );
    }
    let record = Readiness::new(generation, candidate);
    crate::fs::atomic_write(&path, &record.encode()?, 0o644)?;
    Ok(record)
}
