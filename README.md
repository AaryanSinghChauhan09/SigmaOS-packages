# SigmaOS-packages

Package manager frontend for SigmaOS — repository sync, solver-driven
install/remove/upgrade transactions, pluggable payload backends
(dry-run / dpkg / pacman / apt), hold/unhold, autoremove, and an
append-only JSONL journal.

Built on `sigmaos-pkg-core` (package format, dep constraints, PackageDb)
and `sigmaos-pkg-solver` (backtracking solver). Inspired by apt/pacman.

## Commands

```sh
sigmaos-packages sync [--mirror URL]...     # fetch repo.json into cache
sigmaos-packages install <pkgs...> [--dry-run] [-y] [--backend B]
sigmaos-packages remove <pkgs...> [--autoremove] [--purge] [--dry-run]
sigmaos-packages upgrade [--dry-run]        # all non-held installed
sigmaos-packages autoremove [--dry-run]     # auto-installed orphans only
sigmaos-packages search <query> | info <pkg> | list
sigmaos-packages hold <pkg> | unhold <pkg>
sigmaos-packages journal [--last N] | backends
```

Global flags: `--repo PATH` (repo.json), `--spool DIR` (payload dir for
dpkg/pacman backends), `--state DIR`, `--json`.

Mirrors come from `--mirror` or `SIGMAOS_PKG_MIRRORS` (colon-separated);
repo cache defaults to `$SIGMAOS_PKG_REPO` or the XDG state dir.
Payload spool defaults to `SIGMAOS_PKG_SPOOL` or `<state>/spool` —
drop `<name>_<version>_<arch>.deb` (dpkg) or `*.pkg.tar.zst` (pacman)
files there for file-based backends.

`autoremove` only removes packages recorded as auto-installed (deps
pulled by the solver) that nothing else depends on — manually installed
packages are never touched.

## Build & Test

```sh
cargo build
cargo test            # 20 tests
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

## See Also

- [SigmaOS](https://github.com/AaryanSinghChauhan09/SigmaOS) — fleet connector & registry
- [SigmaOS-meta](https://github.com/AaryanSinghChauhan09/SigmaOS-meta) — fleet status & agent guide
- [SigmaOS-ISO](https://github.com/AaryanSinghChauhan09/SigmaOS-ISO) — bootable images + installers
