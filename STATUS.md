# SigmaOS-packages — Status

> **Last Inspected:** 2026-12-25 | **Component ID:** `sigmaos-packages` | **License:** `GPL-3.0-or-later`

## 1. Current Working Status

- **Description:** Package manager frontend — repo sync, solver-driven install/remove/upgrade transactions, backend delegation (dpkg/pacman/apt), hold/autoremove, journal
- **Working State:** **Implemented — engine + CLI complete**
- **Declared Maturity:** `Beta`
- **Test Evidence:** 20 tests (17 lib + 3 integration): repo JSON roundtrip/sync via file:// mirror, best-candidate version pick, install planning with dep ordering, satisfied-install no-op, remove+autoremove via PackageDb, autoremove auto-flag semantics, txn render/JSON, held-package upgrade skip, dry-run execute updating repo state; fmt/clippy clean; e2e verified: sync/search/info/install/remove/list/backends against fixture repo.json
- **Primary Language & Build:** `Rust` (`Cargo.toml`); deps `sigmaos-pkg-core` + `sigmaos-pkg-solver` (git rev-pinned)

## 2. Architecture

- `src/repo.rs` — `RepoFile` schema (candidates/installed/held/**auto**), atomic save, `sync` via curl from mirrors, `best_candidate` version ordering.
- `src/txn.rs` — `plan_install`/`plan_remove`/`plan_upgrade`/`plan_autoremove` over `sigmaos-pkg-solver`'s `Universe`/`Solver` + pkg-core `PackageDb`; `Transaction`/`Op` IR with text+JSON renderers.
- `src/backend.rs` — `Backend` trait; `DryRun`/`Dpkg`/`Pacman`/`Apt` implementations; payload spool resolution `<name>_<version>_<arch>.<ext>`; auto-detect order dpkg→pacman→apt.
- `src/journal.rs` — append-only JSONL at `<state>/journal.jsonl`, `tail` reader.
- `src/lib.rs` — `execute` (removals first, then installs; repo state updated), `state_dir`, repo load/save helpers.
- `src/main.rs` — clap CLI: sync/install/remove/upgrade/autoremove/search/info/list/hold/unhold/journal/backends.

## 3. What's next

- `.deb`/repo metadata ingestion: import apt `Packages` indices or pacman sync dbs into `repo.json` candidates (currently repo.json is produced externally).
- Payload download: fetch `.deb`/tarballs from mirror `Filename:`/URL fields into the spool before backend install.
- Transaction rollback journal replay; `dpkg --audit`-style `check` command.
- SIGMAOS_PKG_MIRRORS default distribution mirror + signature verification.
