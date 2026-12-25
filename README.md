# SigmaOS-packages

SigmaOS package manager frontend — repo sync, solver-driven install/remove/upgrade transactions, backend delegation (dpkg/pacman), journal

- **Category:** Package Management
- **Engine:** packages
- **Tier:** 1
- **Language:** Rust
- **Provides:** sigmaos-packages

Part of the [SigmaOS](https://github.com/AaryanSinghChauhan09/SigmaOS)
multi-repository component ecosystem.

## Build & Test

```sh
cargo build
cargo test
```

## Contract

This component declares its interface in `COMPONENT.toml`:

- `provides` — capabilities other components may depend on
- `depends_on` — component names this component requires

## License

GPL-3.0-or-later — see [LICENSE](LICENSE).
