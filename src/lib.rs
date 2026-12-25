//! SigmaOS-packages — package manager frontend for SigmaOS.
//!
//! Repo sync (`repo.json` mirrors), solver-driven transaction planning
//! (via `sigmaos-pkg-solver`), backend delegation (dry-run/dpkg/pacman/apt),
//! and an append-only JSONL journal. Policy (what to change) is computed
//! here; mechanism (how payloads move) lives in [`backend`].
#![forbid(unsafe_code)]

pub mod backend;
pub mod journal;
pub mod repo;
pub mod txn;

pub use backend::{Backend, BackendError, BackendKind};
pub use repo::{RepoError, RepoFile};
pub use txn::{Op, Transaction, TxnError};

/// State dir: `$SIGMAOS_STATE` or XDG state / `~/.local/state/sigmaos-packages`.
pub fn state_dir() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("SIGMAOS_STATE") {
        return std::path::PathBuf::from(p);
    }
    let base = std::env::var("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|_| {
            std::env::var("HOME").map(|h| std::path::PathBuf::from(h).join(".local/state"))
        })
        .unwrap_or_else(|_| std::path::PathBuf::from("/tmp"));
    base.join("sigmaos-packages")
}

/// Execute a transaction through a backend, then apply the resulting
/// state changes to `repo` and save it. Stops at first backend error
/// (fail-fast; earlier ops already executed are journaled by caller).
pub fn execute(
    backend: &dyn Backend,
    repo: &mut RepoFile,
    txn: &Transaction,
) -> Result<(), BackendError> {
    // removals first (frees conflicts), then installs/upgrades in order
    for name in txn::removal_names(txn) {
        backend.remove(&name)?;
        repo.unmark_installed(&name);
    }
    // collect first: resolve_packages borrows repo immutably
    let installs: Vec<(String, String)> = txn::resolve_packages(repo, txn)
        .iter()
        .map(|(p, _)| (p.name.clone(), p.version.clone()))
        .collect();
    for (name, version) in installs {
        // rebuild a minimal Package view for the backend call
        let pkg = repo
            .candidates
            .iter()
            .find(|p| p.name == name && p.version == version)
            .or_else(|| repo.best_candidate(&name))
            .or_else(|| repo.installed(&name))
            .cloned();
        if let Some(p) = pkg {
            backend.install(&p, None)?;
            repo.mark_installed(&p.name, &version);
        }
    }
    Ok(())
}

/// Load repo from explicit path or default cache.
pub fn load_repo(path: Option<&std::path::Path>) -> Result<RepoFile, RepoError> {
    let p = path
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(repo::default_repo_path);
    if p.exists() {
        RepoFile::load(&p)
    } else {
        Ok(RepoFile::default())
    }
}

/// Save repo to explicit path or default cache.
pub fn save_repo(repo: &RepoFile, path: Option<&std::path::Path>) -> Result<(), RepoError> {
    let p = path
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(repo::default_repo_path);
    repo.save(&p)
}
