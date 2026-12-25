# SigmaOS-packages

Package manager frontend — repo sync, solver-driven install/remove/upgrade transactions, backend delegation (dpkg/pacman/apt), hold/autoremove, journal

## Overview

`SigmaOS-packages` is a SigmaOS component repository (tier 1, Beta maturity).
It follows the fleet-wide engineering principles: single responsibility,
fail-fast errors, secure defaults, AAA-tested code, and SigmaOS identity
only.

## Component Contract

See `COMPONENT.toml` for the machine-readable contract (`provides`,
`depends_on`, maturity). See `AGENTS.md` for agent/contributor rules.
