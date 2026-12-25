//! Append-only JSONL transaction journal.

use crate::txn::{Op, Transaction};
use std::path::{Path, PathBuf};

/// One journal record.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Record {
    /// Unix timestamp (seconds).
    pub ts: u64,
    /// Backend used.
    pub backend: String,
    /// Ops executed (or planned, for dry-run).
    pub ops: Vec<OpJson>,
    /// Whether actually executed.
    pub executed: bool,
}

/// JSON-friendly op.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum OpJson {
    /// install.
    Install { name: String, version: String },
    /// upgrade.
    Upgrade {
        name: String,
        old: String,
        new: String,
    },
    /// remove.
    Remove { name: String },
    /// autoremove.
    Autoremove { name: String },
}

impl From<&Op> for OpJson {
    fn from(op: &Op) -> Self {
        match op {
            Op::Install { name, version } => OpJson::Install {
                name: name.clone(),
                version: version.clone(),
            },
            Op::Upgrade { name, old, new } => OpJson::Upgrade {
                name: name.clone(),
                old: old.clone(),
                new: new.clone(),
            },
            Op::Remove { name } => OpJson::Remove { name: name.clone() },
            Op::Autoremove { name } => OpJson::Autoremove { name: name.clone() },
        }
    }
}

/// Journal path: `<state_dir>/journal.jsonl`.
pub fn journal_path(state_dir: &Path) -> PathBuf {
    state_dir.join("journal.jsonl")
}

/// Append a record.
pub fn append(
    state_dir: &Path,
    backend: &str,
    txn: &Transaction,
    executed: bool,
) -> std::io::Result<()> {
    std::fs::create_dir_all(state_dir)?;
    let rec = Record {
        ts: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        backend: backend.to_string(),
        ops: txn.ops.iter().map(OpJson::from).collect(),
        executed,
    };
    let line = serde_json::to_string(&rec).map_err(std::io::Error::other)?;
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(journal_path(state_dir))?;
    writeln!(f, "{line}")
}

/// Read last `n` records (newest last in file; we return chronological).
pub fn tail(state_dir: &Path, n: usize) -> std::io::Result<Vec<Record>> {
    let path = journal_path(state_dir);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(path)?;
    let mut recs: Vec<Record> = text
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    if recs.len() > n {
        recs = recs.split_off(recs.len() - n);
    }
    Ok(recs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::txn::Op;

    #[test]
    fn append_and_tail() {
        // Arrange
        let d = std::env::temp_dir().join(format!("pkg-journal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut txn = Transaction::default();
        txn.ops.push(Op::Install {
            name: "a".into(),
            version: "1".into(),
        });
        // Act
        append(&d, "dry-run", &txn, false).unwrap();
        txn.ops.push(Op::Remove { name: "b".into() });
        append(&d, "dpkg", &txn, true).unwrap();
        // Assert
        let recs = tail(&d, 10).unwrap();
        assert_eq!(recs.len(), 2);
        assert!(!recs[0].executed);
        assert!(recs[1].executed);
        assert_eq!(recs[1].ops.len(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn tail_empty_when_missing() {
        // Arrange + Act + Assert
        let d = std::env::temp_dir().join("pkg-journal-none");
        assert!(tail(&d, 5).unwrap().is_empty());
    }
}
