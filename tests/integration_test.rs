//! Integration tests for SigmaOS-packages — end-to-end transaction flow
//! against a fixture repo.json using the dry-run backend.

use sigmaos_packages_lib::backend::{self, BackendKind};
use sigmaos_packages_lib::repo::RepoFile;
use sigmaos_packages_lib::txn;
use sigmaos_pkg_core::Package;
use std::path::PathBuf;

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

fn fixture_repo() -> RepoFile {
    let mut r = RepoFile::default();
    r.candidates.push(pkg("libfoo", "1.0", &[], false));
    r.candidates.push(pkg("myapp", "1.0", &["libfoo"], false));
    r
}

#[test]
fn install_plan_then_execute_updates_repo() {
    // Arrange
    let mut repo = fixture_repo();
    let (t, _sol) = txn::plan_install(&repo, &["myapp".into()]).unwrap();
    let backend = backend::make_backend(BackendKind::DryRun, PathBuf::new(), false);
    // Act — dry-run backend "executes" (no-op) but repo state still updates
    sigmaos_packages_lib::execute(backend.as_ref(), &mut repo, &t).unwrap();
    // Assert — both packages now marked installed
    assert!(repo.installed("myapp").is_some());
    assert!(repo.installed("libfoo").is_some());
}

#[test]
fn remove_plan_then_execute_unmarks() {
    // Arrange
    let mut repo = RepoFile::default();
    repo.installed.push(pkg("old", "1.0", &[], true));
    repo.candidates.push(pkg("old", "1.0", &[], false));
    let t = txn::plan_remove(&repo, &["old".into()], false).unwrap();
    let backend = backend::make_backend(BackendKind::DryRun, PathBuf::new(), false);
    // Act
    sigmaos_packages_lib::execute(backend.as_ref(), &mut repo, &t).unwrap();
    // Assert
    assert!(repo.installed("old").is_none());
}

#[test]
fn autoremove_only_touches_auto_flagged() {
    // Arrange — libfoo auto-installed, nothing depends on it; manual stays
    let mut repo = fixture_repo();
    repo.installed.push(pkg("libfoo", "1.0", &[], true));
    repo.installed.push(pkg("manual", "1.0", &[], true));
    repo.auto.push("libfoo".into());
    // Act
    let t = txn::plan_autoremove(&repo);
    // Assert — only libfoo autoremoved
    assert_eq!(t.ops.len(), 1);
    assert!(matches!(&t.ops[0], txn::Op::Autoremove { name } if name == "libfoo"));
}
