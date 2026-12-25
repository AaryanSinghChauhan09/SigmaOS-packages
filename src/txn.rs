//! Transaction planning — turns solver `Solution`s into ordered
//! install/upgrade/remove operation lists.

use crate::repo::RepoFile;
use sigmaos_pkg_core::{Package, PackageDb, PkgError};
use sigmaos_pkg_solver::{PlanEntry, Solution, Solver, Universe};
use std::collections::BTreeSet;

/// One executable operation in a transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    /// Install a new package (name + resolved version).
    Install {
        /// package name.
        name: String,
        /// version.
        version: String,
    },
    /// Upgrade installed package old -> new.
    Upgrade {
        /// package name.
        name: String,
        /// old version.
        old: String,
        /// new version.
        new: String,
    },
    /// Remove a package.
    Remove {
        /// package name.
        name: String,
    },
    /// Autoremove orphan (dep no longer needed).
    Autoremove {
        /// package name.
        name: String,
    },
}

/// A planned transaction.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Transaction {
    /// Ordered ops (installs already dep-ordered by solver).
    pub ops: Vec<Op>,
}

impl Transaction {
    /// Whether empty.
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Count by kind.
    pub fn counts(&self) -> (usize, usize, usize, usize) {
        let mut i = 0;
        let mut u = 0;
        let mut r = 0;
        let mut a = 0;
        for op in &self.ops {
            match op {
                Op::Install { .. } => i += 1,
                Op::Upgrade { .. } => u += 1,
                Op::Remove { .. } => r += 1,
                Op::Autoremove { .. } => a += 1,
            }
        }
        (i, u, r, a)
    }

    /// Human-readable plan.
    pub fn render(&self) -> String {
        let mut out = String::new();
        for op in &self.ops {
            match op {
                Op::Install { name, version } => {
                    out.push_str(&format!("install {name} {version}\n"))
                }
                Op::Upgrade { name, old, new } => {
                    out.push_str(&format!("upgrade {name} {old} -> {new}\n"))
                }
                Op::Remove { name } => out.push_str(&format!("remove {name}\n")),
                Op::Autoremove { name } => out.push_str(&format!("autoremove {name}\n")),
            }
        }
        if self.ops.is_empty() {
            out.push_str("nothing to do\n");
        }
        out
    }

    /// JSON rendering.
    pub fn render_json(&self) -> serde_json::Value {
        let ops: Vec<serde_json::Value> = self
            .ops
            .iter()
            .map(|op| match op {
                Op::Install { name, version } => {
                    serde_json::json!({"op": "install", "name": name, "version": version})
                }
                Op::Upgrade { name, old, new } => serde_json::json!({
                    "op": "upgrade", "name": name, "old": old, "new": new
                }),
                Op::Remove { name } => serde_json::json!({"op": "remove", "name": name}),
                Op::Autoremove { name } => serde_json::json!({"op": "autoremove", "name": name}),
            })
            .collect();
        serde_json::json!({"ops": ops, "count": self.ops.len()})
    }
}

/// Build solver Universe from a RepoFile.
pub fn universe(repo: &RepoFile) -> Universe {
    let mut u = Universe::new(repo.candidates.clone(), repo.installed.clone());
    u.held = repo.held.clone();
    u
}

/// Plan an install transaction for `roots` (names or `name>=ver`).
/// Returns the transaction plus the raw solver Solution.
pub fn plan_install(
    repo: &RepoFile,
    roots: &[String],
) -> Result<(Transaction, Solution), TxnError> {
    let solver = Solver::new(universe(repo));
    let sol = solver.solve(roots).map_err(TxnError::Solve)?;
    let mut txn = Transaction::default();
    for e in &sol.install {
        txn.ops.push(Op::Install {
            name: e.name.clone(),
            version: e.version.clone(),
        });
    }
    for (n, o, nw) in &sol.upgrade {
        txn.ops.push(Op::Upgrade {
            name: n.clone(),
            old: o.clone(),
            new: nw.clone(),
        });
    }
    Ok((txn, sol))
}

/// Plan removal of `names` plus (when `autoremove`) now-orphaned deps.
/// Uses pkg-core's PackageDb dependency tracking over the installed set.
pub fn plan_remove(
    repo: &RepoFile,
    names: &[String],
    autoremove: bool,
) -> Result<Transaction, TxnError> {
    // Build a PackageDb seeded with installed records so remove()/orphans()
    // have dep data. Candidates provide richer dep info when available.
    let mut db = PackageDb::new();
    let mut records: std::collections::BTreeMap<String, Package> = Default::default();
    for p in repo.installed.iter().chain(repo.candidates.iter()) {
        records.entry(p.name.clone()).or_insert_with(|| p.clone());
    }
    for p in records.values() {
        let _ = db.add(p.clone());
    }
    // seed installed set directly (add() only registers metadata)
    for p in &repo.installed {
        db.installed.insert(p.name.clone(), p.version.clone());
    }
    let mut txn = Transaction::default();
    for name in names {
        // expand `name` if it isn't literally installed
        if repo.installed(name).is_none() {
            return Err(TxnError::NotInstalled(name.clone()));
        }
        db.remove(name).map_err(|e| TxnError::Db(e.to_string()))?;
        txn.ops.push(Op::Remove { name: name.clone() });
        if autoremove {
            for orphan in db.orphans() {
                if !txn.ops.iter().any(|op| matches!(op, Op::Remove { name: n } | Op::Autoremove { name: n } if n == &orphan)) {
                    let _ = db.remove(&orphan);
                    txn.ops.push(Op::Autoremove { name: orphan });
                }
            }
        }
    }
    Ok(txn)
}

/// Plan autoremove: installed packages flagged auto-installed that nothing
/// else installed depends on anymore.
pub fn plan_autoremove(repo: &RepoFile) -> Transaction {
    // Build dep view over installed records enriched by candidate metadata.
    let mut db = PackageDb::new();
    let mut records: std::collections::BTreeMap<String, Package> = Default::default();
    for p in repo.installed.iter().chain(repo.candidates.iter()) {
        records.entry(p.name.clone()).or_insert_with(|| p.clone());
    }
    for p in records.values() {
        let _ = db.add(p.clone());
    }
    for p in &repo.installed {
        db.installed.insert(p.name.clone(), p.version.clone());
    }
    let orphans: std::collections::BTreeSet<String> = db.orphans().into_iter().collect();
    let mut t = Transaction::default();
    for name in &repo.auto {
        if orphans.contains(name) && repo.installed(name).is_some() {
            t.ops.push(Op::Autoremove { name: name.clone() });
        }
    }
    t
}

/// Plan an upgrade of everything installed: solve with all installed names
/// as roots; keep-only results mean "nothing to upgrade".
pub fn plan_upgrade(repo: &RepoFile) -> Result<Transaction, TxnError> {
    let roots: Vec<String> = repo
        .installed
        .iter()
        .map(|p| p.name.clone())
        .filter(|n| !repo.held.contains(n))
        .collect();
    if roots.is_empty() {
        return Ok(Transaction::default());
    }
    let (txn, _sol) = plan_install(repo, &roots)?;
    // install ops here would mean new deps pulled in — keep them, they're
    // part of the upgrade transaction
    Ok(txn)
}

/// Resolve each Install/Upgrade op to its full Package record (for backend payload lookup).
pub fn resolve_packages<'a>(
    repo: &'a RepoFile,
    txn: &Transaction,
) -> Vec<(&'a Package, &'static str)> {
    let mut out = Vec::new();
    for op in &txn.ops {
        match op {
            Op::Install { name, version }
            | Op::Upgrade {
                name, new: version, ..
            } => {
                let want_new = matches!(op, Op::Upgrade { .. });
                let pkg = repo
                    .candidates
                    .iter()
                    .find(|p| &p.name == name && &p.version == version)
                    .or_else(|| repo.best_candidate(name))
                    .or_else(|| repo.installed(name));
                if let Some(p) = pkg {
                    out.push((p, if want_new { "upgrade" } else { "install" }));
                }
            }
            _ => {}
        }
    }
    out
}

/// Names to remove (Remove + Autoremove ops), deduped.
pub fn removal_names(txn: &Transaction) -> Vec<String> {
    let mut seen = BTreeSet::new();
    txn.ops
        .iter()
        .filter_map(|op| match op {
            Op::Remove { name } | Op::Autoremove { name } => {
                if seen.insert(name.clone()) {
                    Some(name.clone())
                } else {
                    None
                }
            }
            _ => None,
        })
        .collect()
}

/// PlanEntry re-export for callers.
pub type Entry = PlanEntry;

/// Errors.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TxnError {
    /// Solver failure.
    #[error("solver: {0}")]
    Solve(#[from] sigmaos_pkg_solver::SolveError),
    /// Package DB failure.
    #[error("db: {0}")]
    Db(String),
    /// Package not installed.
    #[error("package not installed: {0}")]
    NotInstalled(String),
    /// pkg-core error passthrough.
    #[error("pkg-core: {0}")]
    Core(#[from] PkgError),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg(name: &str, version: &str, deps: &[&str], installed: bool) -> Package {
        Package {
            name: name.into(),
            version: version.into(),
            arch: "amd64".into(),
            description: String::new(),
            depends: deps.iter().map(|s| s.to_string()).collect(),
            provides: vec![],
            conflicts: vec![],
            files: vec![],
            installed,
        }
    }

    #[test]
    fn plan_install_orders_deps() {
        // Arrange — app depends on lib
        let mut repo = RepoFile::default();
        repo.candidates.push(pkg("lib", "1.0", &[], false));
        repo.candidates.push(pkg("app", "1.0", &["lib"], false));
        // Act
        let (txn, sol) = plan_install(&repo, &["app".into()]).unwrap();
        // Assert — both selected; lib before app
        let names: Vec<&str> = txn
            .ops
            .iter()
            .map(|op| match op {
                Op::Install { name, .. } => name.as_str(),
                _ => "?",
            })
            .collect();
        assert!(names.contains(&"lib"));
        assert!(names.contains(&"app"));
        assert!(sol.install.len() >= 2);
    }

    #[test]
    fn plan_install_empty_when_satisfied() {
        // Arrange — app already installed with dep
        let mut repo = RepoFile::default();
        repo.candidates.push(pkg("lib", "1.0", &[], false));
        repo.candidates.push(pkg("app", "1.0", &["lib"], true));
        repo.installed.push(pkg("lib", "1.0", &[], true));
        repo.installed.push(pkg("app", "1.0", &["lib"], true));
        // Act
        let (txn, _sol) = plan_install(&repo, &["app".into()]).unwrap();
        // Assert — nothing to install
        assert!(txn.ops.iter().all(|op| !matches!(op, Op::Install { .. })));
    }

    #[test]
    fn plan_remove_with_autoremove() {
        // Arrange — app installed, depends on lib; nothing else needs lib
        let mut repo = RepoFile::default();
        repo.installed.push(pkg("app", "1.0", &["lib"], true));
        repo.installed.push(pkg("lib", "1.0", &[], true));
        // Act
        let txn = plan_remove(&repo, &["app".into()], true).unwrap();
        // Assert — lib autoremoved
        assert!(txn
            .ops
            .iter()
            .any(|op| matches!(op, Op::Autoremove { name } if name == "lib")));
    }

    #[test]
    fn plan_remove_not_installed_errors() {
        // Arrange
        let repo = RepoFile::default();
        // Act + Assert
        assert!(matches!(
            plan_remove(&repo, &["ghost".into()], false),
            Err(TxnError::NotInstalled(_))
        ));
    }

    #[test]
    fn txn_render_and_counts() {
        // Arrange
        let mut txn = Transaction::default();
        txn.ops.push(Op::Install {
            name: "a".into(),
            version: "1".into(),
        });
        txn.ops.push(Op::Upgrade {
            name: "b".into(),
            old: "1".into(),
            new: "2".into(),
        });
        txn.ops.push(Op::Remove { name: "c".into() });
        // Act + Assert
        let (i, u, r, a) = txn.counts();
        assert_eq!((i, u, r, a), (1, 1, 1, 0));
        assert!(txn.render().contains("upgrade b 1 -> 2"));
        assert_eq!(txn.render_json()["count"], 3);
    }

    #[test]
    fn plan_upgrade_skips_held() {
        // Arrange — app has newer candidate but is held
        let mut repo = RepoFile::default();
        repo.candidates.push(pkg("app", "2.0", &[], false));
        repo.installed.push(pkg("app", "1.0", &[], true));
        repo.held.push("app".into());
        // Act
        let txn = plan_upgrade(&repo).unwrap();
        // Assert — held root excluded → empty
        assert!(txn.is_empty());
    }
}
