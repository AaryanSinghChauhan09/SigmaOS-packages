//! Repository metadata: repo.json (candidates + installed + held),
//! mirror sync via curl, atomic local cache.

use sigmaos_pkg_core::Package;
use std::path::{Path, PathBuf};

/// On-disk repository description (same schema as sigmaos-pkg-solver).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct RepoFile {
    /// Installable candidates (multiple versions per name allowed).
    #[serde(default)]
    pub candidates: Vec<Package>,
    /// Installed package records.
    #[serde(default)]
    pub installed: Vec<Package>,
    /// Held package names (never upgraded).
    #[serde(default)]
    pub held: Vec<String>,
    /// Automatically-installed packages (pulled as deps) — autoremove
    /// candidates once nothing depends on them.
    #[serde(default)]
    pub auto: Vec<String>,
}

impl RepoFile {
    /// Load from a JSON file.
    pub fn load(path: &Path) -> Result<Self, RepoError> {
        let text = std::fs::read_to_string(path).map_err(|e| RepoError::Io {
            path: path.display().to_string(),
            err: e.to_string(),
        })?;
        serde_json::from_str(&text).map_err(|e| RepoError::Parse(e.to_string()))
    }

    /// Save atomically (tmp + rename).
    pub fn save(&self, path: &Path) -> Result<(), RepoError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| RepoError::Io {
                path: parent.display().to_string(),
                err: e.to_string(),
            })?;
        }
        let text =
            serde_json::to_string_pretty(self).map_err(|e| RepoError::Parse(e.to_string()))?;
        let tmp = path.with_extension("tmp-sigmaos-packages");
        std::fs::write(&tmp, text).map_err(|e| RepoError::Io {
            path: tmp.display().to_string(),
            err: e.to_string(),
        })?;
        std::fs::rename(&tmp, path).map_err(|e| RepoError::Io {
            path: path.display().to_string(),
            err: e.to_string(),
        })
    }

    /// Merge installed state from a PackageDb snapshot (name->version map).
    pub fn mark_installed(&mut self, name: &str, version: &str) {
        for p in &mut self.installed {
            if p.name == name {
                p.version = version.to_string();
                p.installed = true;
                return;
            }
        }
        // synthesize a minimal installed record if absent
        self.installed.push(Package {
            name: name.to_string(),
            version: version.to_string(),
            arch: "any".to_string(),
            description: String::new(),
            depends: Vec::new(),
            provides: Vec::new(),
            conflicts: Vec::new(),
            files: Vec::new(),
            installed: true,
        });
    }

    /// Remove an installed record by name.
    pub fn unmark_installed(&mut self, name: &str) {
        self.installed.retain(|p| p.name != name);
        self.held.retain(|h| h != name);
        self.auto.retain(|a| a != name);
    }

    /// Mark a package as auto-installed (dependency, not user-requested).
    pub fn mark_auto(&mut self, name: &str) {
        if !self.auto.iter().any(|a| a == name) {
            self.auto.push(name.to_string());
        }
    }

    /// Mark a package as manually installed (protected from autoremove).
    pub fn mark_manual(&mut self, name: &str) {
        self.auto.retain(|a| a != name);
    }

    /// Find best candidate for `name` (highest version via pkg-core Version parse; fallback lexical).
    pub fn best_candidate(&self, name: &str) -> Option<&Package> {
        self.candidates
            .iter()
            .filter(|p| p.name == name && !p.installed)
            .max_by(|a, b| compare_versions(&a.version, &b.version))
    }

    /// Find installed record by name.
    pub fn installed(&self, name: &str) -> Option<&Package> {
        self.installed.iter().find(|p| p.name == name)
    }
}

/// Version comparison: pkg-core `Version` when parseable, else semver-ish
/// tuple compare on dotted numerics, else lexical.
fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    use sigmaos_pkg_core::Version;
    match (Version::parse(a), Version::parse(b)) {
        (Some(x), Some(y)) => (x.major, x.minor, x.patch).cmp(&(y.major, y.minor, y.patch)),
        _ => {
            let na: Vec<u64> = a
                .split(|c: char| !c.is_ascii_digit())
                .filter_map(|s| s.parse().ok())
                .collect();
            let nb: Vec<u64> = b
                .split(|c: char| !c.is_ascii_digit())
                .filter_map(|s| s.parse().ok())
                .collect();
            na.cmp(&nb).then_with(|| a.cmp(b))
        }
    }
}

/// Default on-disk repo path: `$SIGMAOS_PKG_REPO`, else XDG state dir.
pub fn default_repo_path() -> PathBuf {
    if let Ok(p) = std::env::var("SIGMAOS_PKG_REPO") {
        return PathBuf::from(p);
    }
    let base = std::env::var("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|_| std::env::var("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_else(|_| PathBuf::from("/tmp"));
    base.join("sigmaos-packages").join("repo.json")
}

/// Default mirror list env: `SIGMAOS_PKG_MIRRORS` (colon-separated URLs/paths).
pub fn default_mirrors() -> Vec<String> {
    std::env::var("SIGMAOS_PKG_MIRRORS")
        .map(|s| s.split(':').map(str::to_string).collect())
        .unwrap_or_default()
}

/// Fetch `url` to `dest` via curl (supports file://, http(s)://).
/// Returns bytes fetched. Uses `curl -fsSL`.
pub fn fetch(url: &str, dest: &Path) -> Result<u64, RepoError> {
    let out = std::process::Command::new("curl")
        .args(["-fsSL", "--max-time", "60", "-o"])
        .arg(dest)
        .arg(url)
        .output()
        .map_err(|e| RepoError::Fetch(format!("curl spawn: {e}")))?;
    if !out.status.success() {
        return Err(RepoError::Fetch(format!(
            "curl {} failed: {}",
            url,
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    std::fs::metadata(dest)
        .map(|m| m.len())
        .map_err(|e| RepoError::Io {
            path: dest.display().to_string(),
            err: e.to_string(),
        })
}

/// Sync repo.json from the first reachable mirror into `dest` atomically.
/// Tries each mirror in order; succeeds on the first that yields valid JSON.
pub fn sync(mirrors: &[String], dest: &Path) -> Result<RepoFile, RepoError> {
    if mirrors.is_empty() {
        return Err(RepoError::Fetch(
            "no mirrors configured (set SIGMAOS_PKG_MIRRORS or pass --mirror)".into(),
        ));
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| RepoError::Io {
            path: parent.display().to_string(),
            err: e.to_string(),
        })?;
    }
    let tmp = dest.with_extension("download");
    let mut last_err = String::new();
    for m in mirrors {
        let url = if m.ends_with("repo.json") {
            m.clone()
        } else {
            format!("{}/repo.json", m.trim_end_matches('/'))
        };
        match fetch(&url, &tmp).and_then(|_| RepoFile::load(&tmp)) {
            Ok(repo) => {
                repo.save(dest)?;
                let _ = std::fs::remove_file(&tmp);
                return Ok(repo);
            }
            Err(e) => {
                last_err = e.to_string();
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }
    Err(RepoError::Fetch(format!(
        "all mirrors failed; last: {last_err}"
    )))
}

/// Errors.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RepoError {
    /// IO failure.
    #[error("io {path}: {err}")]
    Io {
        /// path.
        path: String,
        /// error.
        err: String,
    },
    /// JSON parse failure.
    #[error("repo parse: {0}")]
    Parse(String),
    /// Fetch failure.
    #[error("fetch: {0}")]
    Fetch(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg(name: &str, version: &str, installed: bool) -> Package {
        Package {
            name: name.into(),
            version: version.into(),
            arch: "amd64".into(),
            description: String::new(),
            depends: vec![],
            provides: vec![],
            conflicts: vec![],
            files: vec![],
            installed,
        }
    }

    #[test]
    fn repo_roundtrip() {
        // Arrange
        let d = std::env::temp_dir().join(format!("pkg-repo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("repo.json");
        let mut r = RepoFile::default();
        r.candidates.push(pkg("a", "1.0", false));
        r.installed.push(pkg("b", "2.0", true));
        // Act
        r.save(&p).unwrap();
        let back = RepoFile::load(&p).unwrap();
        // Assert
        assert_eq!(back.candidates.len(), 1);
        assert_eq!(back.installed[0].name, "b");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn best_candidate_picks_highest() {
        // Arrange
        let mut r = RepoFile::default();
        r.candidates.push(pkg("a", "1.0", false));
        r.candidates.push(pkg("a", "2.0", false));
        r.candidates.push(pkg("a", "1.10", false));
        // Act + Assert — 1.10 > 2.0? numeric tuple: (1,10,0) < (2,0,0) → 2.0 wins
        assert_eq!(r.best_candidate("a").unwrap().version, "2.0");
    }

    #[test]
    fn mark_and_unmark_installed() {
        // Arrange
        let mut r = RepoFile::default();
        // Act
        r.mark_installed("newpkg", "1.2");
        // Assert
        assert!(r.installed("newpkg").is_some());
        r.unmark_installed("newpkg");
        assert!(r.installed("newpkg").is_none());
    }

    #[test]
    fn sync_from_file_mirror() {
        // Arrange — file:// mirror dir containing repo.json
        let d = std::env::temp_dir().join(format!("pkg-mirror-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let mut r = RepoFile::default();
        r.candidates.push(pkg("x", "1.0", false));
        r.save(&d.join("repo.json")).unwrap();
        let dest = d.join("cache").join("repo.json");
        // Act
        let got = sync(&[format!("file://{}", d.display())], &dest).unwrap();
        // Assert
        assert_eq!(got.candidates.len(), 1);
        assert!(dest.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn sync_no_mirrors_errors() {
        // Arrange + Act + Assert
        assert!(sync(&[], Path::new("/tmp/nope.json")).is_err());
    }
}
