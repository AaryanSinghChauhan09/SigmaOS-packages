//! Install/remove backends — mechanism only. Policy (what to install)
//! lives in the solver transaction layer; backends execute payload ops.

use sigmaos_pkg_core::Package;
use std::path::PathBuf;

/// A payload backend.
pub trait Backend {
    /// Backend name for display/journal.
    fn name(&self) -> &'static str;
    /// Whether the backend can execute on this system.
    fn available(&self) -> bool;
    /// Install a package payload. `deb_path` is the resolved local file
    /// for file-based backends; `None` for name-based backends (apt).
    fn install(&self, pkg: &Package, payload: Option<&std::path::Path>)
        -> Result<(), BackendError>;
    /// Remove an installed package by name.
    fn remove(&self, name: &str) -> Result<(), BackendError>;
}

/// Errors from backend execution.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum BackendError {
    /// Command missing or failed to spawn.
    #[error("backend '{backend}' unavailable: {err}")]
    Unavailable {
        /// backend name.
        backend: &'static str,
        /// error.
        err: String,
    },
    /// Command exited non-zero.
    #[error("backend '{backend}' command failed ({cmd}): {stderr}")]
    Failed {
        /// backend name.
        backend: &'static str,
        /// command line.
        cmd: String,
        /// stderr.
        stderr: String,
    },
    /// Payload file missing for file-based backend.
    #[error("no payload for {name}-{version}: expected {path}")]
    MissingPayload {
        /// package name.
        name: String,
        /// version.
        version: String,
        /// expected path.
        path: String,
    },
}

/// Run a command, erroring on non-zero exit.
fn run(cmd: &str, args: &[&str], backend: &'static str) -> Result<(), BackendError> {
    let out = std::process::Command::new(cmd)
        .args(args)
        .output()
        .map_err(|e| BackendError::Unavailable {
            backend,
            err: e.to_string(),
        })?;
    if !out.status.success() {
        return Err(BackendError::Failed {
            backend,
            cmd: format!("{cmd} {}", args.join(" ")),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(())
}

/// Which backend to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackendKind {
    /// Print the transaction without executing.
    #[default]
    DryRun,
    /// dpkg -i / dpkg -r with .deb payloads from a spool dir.
    Dpkg,
    /// pacman -U / pacman -R with package tarballs from a spool dir.
    Pacman,
    /// apt-get install/remove by name (delegates resolution to apt).
    Apt,
}

impl BackendKind {
    /// Parse from CLI string.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "dry-run" | "dryrun" => Some(Self::DryRun),
            "dpkg" => Some(Self::Dpkg),
            "pacman" => Some(Self::Pacman),
            "apt" => Some(Self::Apt),
            _ => None,
        }
    }

    /// All kind names.
    pub fn names() -> &'static [&'static str] {
        &["dry-run", "dpkg", "pacman", "apt"]
    }
}

/// Dry-run backend — records ops for display, executes nothing.
#[derive(Debug, Default)]
pub struct DryRunBackend;

impl Backend for DryRunBackend {
    fn name(&self) -> &'static str {
        "dry-run"
    }
    fn available(&self) -> bool {
        true
    }
    fn install(
        &self,
        pkg: &Package,
        _payload: Option<&std::path::Path>,
    ) -> Result<(), BackendError> {
        log::info!("dry-run install {} {}", pkg.name, pkg.version);
        Ok(())
    }
    fn remove(&self, name: &str) -> Result<(), BackendError> {
        log::info!("dry-run remove {name}");
        Ok(())
    }
}

/// Resolve a payload file in the spool dir: `<name>_<version>_<arch>.<ext>`
/// or `<name>-<version>.<ext>`; `ext` per backend.
fn find_payload(spool: &std::path::Path, pkg: &Package, exts: &[&str]) -> Option<PathBuf> {
    for ext in exts {
        for stem in [
            format!("{}_{}_{}", pkg.name, pkg.version, pkg.arch),
            format!("{}-{}", pkg.name, pkg.version),
            format!("{}_{}", pkg.name, pkg.version),
        ] {
            let p = spool.join(format!("{stem}.{ext}"));
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

/// dpkg backend — `dpkg -i file.deb` / `dpkg -r name` / `dpkg --purge name`.
pub struct DpkgBackend {
    /// Spool dir containing .deb payloads (`SIGMAOS_PKG_SPOOL` or --spool).
    pub spool: PathBuf,
    /// Purge instead of remove.
    pub purge: bool,
}

impl Backend for DpkgBackend {
    fn name(&self) -> &'static str {
        "dpkg"
    }
    fn available(&self) -> bool {
        std::process::Command::new("dpkg")
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
    fn install(
        &self,
        pkg: &Package,
        payload: Option<&std::path::Path>,
    ) -> Result<(), BackendError> {
        let path = payload
            .map(|p| p.to_path_buf())
            .or_else(|| find_payload(&self.spool, pkg, &["deb"]))
            .ok_or_else(|| BackendError::MissingPayload {
                name: pkg.name.clone(),
                version: pkg.version.clone(),
                path: self.spool.display().to_string(),
            })?;
        run("dpkg", &["-i", &path.display().to_string()], "dpkg")
    }
    fn remove(&self, name: &str) -> Result<(), BackendError> {
        if self.purge {
            run("dpkg", &["--purge", name], "dpkg")
        } else {
            run("dpkg", &["-r", name], "dpkg")
        }
    }
}

/// pacman backend — `pacman -U pkg.tar.zst` / `pacman -R name`.
pub struct PacmanBackend {
    /// Spool dir containing package tarballs.
    pub spool: PathBuf,
}

impl Backend for PacmanBackend {
    fn name(&self) -> &'static str {
        "pacman"
    }
    fn available(&self) -> bool {
        std::process::Command::new("pacman")
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
    fn install(
        &self,
        pkg: &Package,
        payload: Option<&std::path::Path>,
    ) -> Result<(), BackendError> {
        let path = payload
            .map(|p| p.to_path_buf())
            .or_else(|| {
                find_payload(
                    &self.spool,
                    pkg,
                    &["pkg.tar.zst", "pkg.tar.xz", "pkg.tar.gz"],
                )
            })
            .ok_or_else(|| BackendError::MissingPayload {
                name: pkg.name.clone(),
                version: pkg.version.clone(),
                path: self.spool.display().to_string(),
            })?;
        run(
            "pacman",
            &["-U", "--noconfirm", &path.display().to_string()],
            "pacman",
        )
    }
    fn remove(&self, name: &str) -> Result<(), BackendError> {
        run("pacman", &["-Rns", "--noconfirm", name], "pacman")
    }
}

/// apt backend — delegates by name (`apt-get install -y`). Resolution is
/// advisory here (solver already computed the plan); apt performs its own.
pub struct AptBackend;

impl Backend for AptBackend {
    fn name(&self) -> &'static str {
        "apt"
    }
    fn available(&self) -> bool {
        std::process::Command::new("apt-get")
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
    fn install(
        &self,
        pkg: &Package,
        _payload: Option<&std::path::Path>,
    ) -> Result<(), BackendError> {
        run("apt-get", &["install", "-y", &pkg.name], "apt")
    }
    fn remove(&self, name: &str) -> Result<(), BackendError> {
        run("apt-get", &["remove", "-y", name], "apt")
    }
}

/// Build a backend by kind. `spool` used by file-based backends.
pub fn make_backend(kind: BackendKind, spool: PathBuf, purge: bool) -> Box<dyn Backend> {
    match kind {
        BackendKind::DryRun => Box::new(DryRunBackend),
        BackendKind::Dpkg => Box::new(DpkgBackend { spool, purge }),
        BackendKind::Pacman => Box::new(PacmanBackend { spool }),
        BackendKind::Apt => Box::new(AptBackend),
    }
}

/// Default spool dir: `$SIGMAOS_PKG_SPOOL` or state dir `spool/`.
pub fn default_spool() -> PathBuf {
    if let Ok(p) = std::env::var("SIGMAOS_PKG_SPOOL") {
        return PathBuf::from(p);
    }
    crate::state_dir().join("spool")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_parse_roundtrip() {
        for k in BackendKind::names() {
            assert_eq!(BackendKind::parse(k), Some(BackendKind::parse(k).unwrap()));
        }
        assert_eq!(BackendKind::parse("bogus"), None);
        assert_eq!(BackendKind::parse("dpkg"), Some(BackendKind::Dpkg));
    }

    #[test]
    fn dry_run_always_available() {
        // Arrange + Act + Assert
        assert!(DryRunBackend.available());
    }

    #[test]
    fn missing_payload_errors() {
        // Arrange
        let b = DpkgBackend {
            spool: PathBuf::from("/nonexistent-spool"),
            purge: false,
        };
        let p = Package {
            name: "ghost".into(),
            version: "9.9".into(),
            arch: "amd64".into(),
            description: String::new(),
            depends: vec![],
            provides: vec![],
            conflicts: vec![],
            files: vec![],
            installed: false,
        };
        // Act
        let r = b.install(&p, None);
        // Assert
        assert!(matches!(r, Err(BackendError::MissingPayload { .. })));
    }

    #[test]
    fn find_payload_matches_stems() {
        // Arrange
        let d = std::env::temp_dir().join(format!("pkg-spool-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("foo_1.0_amd64.deb"), b"x").unwrap();
        let p = Package {
            name: "foo".into(),
            version: "1.0".into(),
            arch: "amd64".into(),
            description: String::new(),
            depends: vec![],
            provides: vec![],
            conflicts: vec![],
            files: vec![],
            installed: false,
        };
        // Act + Assert
        assert!(find_payload(&d, &p, &["deb"]).is_some());
        let _ = std::fs::remove_dir_all(&d);
    }
}
