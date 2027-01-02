#![forbid(unsafe_code)]

//! sigmaos-packages — SigmaOS package manager frontend.
//!
//! Commands: sync | install | remove | upgrade | autoremove | search |
//! info | list | hold | unhold | journal | backends

use clap::{Parser, Subcommand};
use sigmaos_packages_lib::backend::{self, BackendKind};
use sigmaos_packages_lib::journal;
use sigmaos_packages_lib::repo;
use sigmaos_packages_lib::txn;
use sigmaos_packages_lib::{self as pkg, RepoFile};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "sigmaos-packages",
    about = "SigmaOS package manager frontend",
    version
)]
struct Cli {
    /// Repository JSON path (default: state cache or $SIGMAOS_PKG_REPO).
    #[arg(long, global = true)]
    repo: Option<PathBuf>,
    /// Package payload spool dir (dpkg/pacman backends).
    #[arg(long, global = true)]
    spool: Option<PathBuf>,
    /// State dir override.
    #[arg(long, global = true)]
    state: Option<PathBuf>,
    /// Emit machine-readable JSON.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Fetch repo.json from mirrors into the local cache.
    Sync {
        /// Mirror URL/path (repeatable; overrides SIGMAOS_PKG_MIRRORS).
        #[arg(long)]
        mirror: Vec<String>,
    },
    /// Install packages (solver-planned transaction).
    Install {
        /// Package names (name or name>=version).
        packages: Vec<String>,
        /// Plan only, execute nothing.
        #[arg(long)]
        dry_run: bool,
        /// Skip confirmation prompt.
        #[arg(long, short = 'y')]
        yes: bool,
        /// Backend: dry-run|dpkg|pacman|apt (default: auto-detect).
        #[arg(long)]
        backend: Option<String>,
    },
    /// Remove packages; --autoremove also drops orphaned deps.
    Remove {
        packages: Vec<String>,
        #[arg(long)]
        autoremove: bool,
        #[arg(long)]
        dry_run: bool,
        #[arg(long, short = 'y')]
        yes: bool,
        #[arg(long)]
        backend: Option<String>,
        /// dpkg backend: purge instead of remove.
        #[arg(long)]
        purge: bool,
    },
    /// Plan upgrades for all non-held installed packages.
    Upgrade {
        #[arg(long)]
        dry_run: bool,
        #[arg(long, short = 'y')]
        yes: bool,
        #[arg(long)]
        backend: Option<String>,
    },
    /// Remove orphaned dependencies only.
    Autoremove {
        #[arg(long)]
        dry_run: bool,
        #[arg(long, short = 'y')]
        yes: bool,
        #[arg(long)]
        backend: Option<String>,
    },
    /// Search candidates and installed by name/description.
    Search { query: String },
    /// Show package details.
    Info { package: String },
    /// List installed packages.
    List,
    /// Hold a package (never upgrade).
    Hold { package: String },
    /// Unhold a package.
    Unhold { package: String },
    /// Show recent journal entries.
    Journal {
        /// Number of entries.
        #[arg(long, default_value = "10")]
        last: usize,
    },
    /// List available backends and their availability.
    Backends,
}

fn state_dir(cli_state: &Option<PathBuf>) -> PathBuf {
    cli_state.clone().unwrap_or_else(pkg::state_dir)
}

fn pick_backend(
    kind_str: Option<&str>,
    spool: PathBuf,
    purge: bool,
    dry_run_forced: bool,
) -> Result<Box<dyn backend::Backend>, String> {
    if dry_run_forced {
        return Ok(backend::make_backend(BackendKind::DryRun, spool, purge));
    }
    let kind = match kind_str {
        Some(s) => BackendKind::parse(s)
            .ok_or_else(|| {
                format!(
                    "unknown backend '{s}' ({} )",
                    BackendKind::names().join(", ")
                )
            })
            .map(|k| (k, s.to_string()))?,
        None => {
            // auto-detect: dpkg, then pacman, then apt
            for (k, _s) in [
                (BackendKind::Dpkg, "dpkg"),
                (BackendKind::Pacman, "pacman"),
                (BackendKind::Apt, "apt"),
            ] {
                let b = backend::make_backend(k, spool.clone(), purge);
                if b.available() {
                    return Ok(b);
                }
            }
            return Err("no backend available (dpkg/pacman/apt not found)".into());
        }
    };
    let b = backend::make_backend(kind.0, spool, purge);
    if !b.available() && kind.0 != BackendKind::DryRun {
        return Err(format!(
            "backend '{}' is not available on this system",
            kind.1
        ));
    }
    Ok(b)
}

fn confirm(txn: &txn::Transaction, yes: bool) -> bool {
    if yes || txn.is_empty() {
        return true;
    }
    eprint!("{}Proceed? [y/N] ", txn.render());
    use std::io::Write;
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).ok();
    matches!(line.trim().to_lowercase().as_str(), "y" | "yes")
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let res = match &cli.command {
        Commands::Sync { mirror } => cmd_sync(&cli, mirror),
        Commands::Install {
            packages,
            dry_run,
            yes,
            backend,
        } => cmd_install(&cli, packages, *dry_run, *yes, backend.as_deref()),
        Commands::Remove {
            packages,
            autoremove,
            dry_run,
            yes,
            backend,
            purge,
        } => cmd_remove(
            &cli,
            packages,
            *autoremove,
            *dry_run,
            *yes,
            backend.as_deref(),
            *purge,
        ),
        Commands::Upgrade {
            dry_run,
            yes,
            backend,
        } => cmd_upgrade(&cli, *dry_run, *yes, backend.as_deref()),
        Commands::Autoremove {
            dry_run,
            yes,
            backend,
        } => cmd_autoremove(&cli, *dry_run, *yes, backend.as_deref()),
        Commands::Search { query } => cmd_search(&cli, query),
        Commands::Info { package } => cmd_info(&cli, package),
        Commands::List => cmd_list(&cli),
        Commands::Hold { package } => cmd_hold(&cli, package, true),
        Commands::Unhold { package } => cmd_hold(&cli, package, false),
        Commands::Journal { last } => cmd_journal(&cli, *last),
        Commands::Backends => cmd_backends(&cli),
    };
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn cmd_sync(cli: &Cli, mirror: &[String]) -> Result<(), String> {
    let dest = cli.repo.clone().unwrap_or_else(repo::default_repo_path);
    let mirrors = if mirror.is_empty() {
        repo::default_mirrors()
    } else {
        mirror.to_vec()
    };
    let r = repo::sync(&mirrors, &dest).map_err(|e| e.to_string())?;
    if cli.json {
        println!(
            "{}",
            serde_json::json!({
                "repo": dest.display().to_string(),
                "candidates": r.candidates.len(),
                "installed": r.installed.len(),
                "held": r.held.len(),
            })
        );
    } else {
        println!(
            "synced {} candidates, {} installed, {} held -> {}",
            r.candidates.len(),
            r.installed.len(),
            r.held.len(),
            dest.display()
        );
    }
    Ok(())
}

fn cmd_install(
    cli: &Cli,
    packages: &[String],
    dry_run: bool,
    yes: bool,
    backend: Option<&str>,
) -> Result<(), String> {
    if packages.is_empty() {
        return Err("install needs at least one package".into());
    }
    let repo = pkg::load_repo(cli.repo.as_deref()).map_err(|e| e.to_string())?;
    let roots: Vec<String> = packages.to_vec();
    let root_names: std::collections::BTreeSet<String> = roots
        .iter()
        .map(|r| sigmaos_pkg_core::parse_dep(r).0)
        .collect();
    let (txn, _sol) = txn::plan_install(&repo, &roots).map_err(|e| e.to_string())?;
    // installs not requested by name are auto-installed deps
    let auto: Vec<String> = txn
        .ops
        .iter()
        .filter_map(|op| match op {
            txn::Op::Install { name, .. } if !root_names.contains(name) => Some(name.clone()),
            _ => None,
        })
        .collect();
    execute_or_plan_auto(
        cli,
        repo,
        txn,
        ExecOpts {
            dry_run,
            yes,
            backend,
            purge: false,
            auto: &auto,
        },
    )
}

fn cmd_remove(
    cli: &Cli,
    packages: &[String],
    autoremove: bool,
    dry_run: bool,
    yes: bool,
    backend: Option<&str>,
    purge: bool,
) -> Result<(), String> {
    if packages.is_empty() {
        return Err("remove needs at least one package".into());
    }
    let mut repo = pkg::load_repo(cli.repo.as_deref()).map_err(|e| e.to_string())?;
    let txn = txn::plan_remove(
        &repo,
        &packages.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        autoremove,
    )
    .map_err(|e| e.to_string())?;
    execute_or_plan_mut_auto(
        cli,
        &mut repo,
        txn,
        ExecOpts {
            dry_run,
            yes,
            backend,
            purge,
            auto: &[],
        },
    )
}

fn cmd_upgrade(cli: &Cli, dry_run: bool, yes: bool, backend: Option<&str>) -> Result<(), String> {
    let mut repo = pkg::load_repo(cli.repo.as_deref()).map_err(|e| e.to_string())?;
    let txn = txn::plan_upgrade(&repo).map_err(|e| e.to_string())?;
    let auto: Vec<String> = txn
        .ops
        .iter()
        .filter_map(|op| match op {
            txn::Op::Install { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect();
    execute_or_plan_mut_auto(
        cli,
        &mut repo,
        txn,
        ExecOpts {
            dry_run,
            yes,
            backend,
            purge: false,
            auto: &auto,
        },
    )
}

fn cmd_autoremove(
    cli: &Cli,
    dry_run: bool,
    yes: bool,
    backend: Option<&str>,
) -> Result<(), String> {
    let mut repo = pkg::load_repo(cli.repo.as_deref()).map_err(|e| e.to_string())?;
    let txn = txn::plan_autoremove(&repo);
    execute_or_plan_mut_auto(
        cli,
        &mut repo,
        txn,
        ExecOpts {
            dry_run,
            yes,
            backend,
            purge: false,
            auto: &[],
        },
    )
}

/// Execution options shared by install/remove/upgrade/autoremove paths.
struct ExecOpts<'a> {
    dry_run: bool,
    yes: bool,
    backend: Option<&'a str>,
    purge: bool,
    auto: &'a [String],
}

fn execute_or_plan_auto(
    cli: &Cli,
    mut repo: RepoFile,
    txn: txn::Transaction,
    opts: ExecOpts<'_>,
) -> Result<(), String> {
    execute_or_plan_mut_auto(cli, &mut repo, txn, opts)
        .and_then(|_| pkg::save_repo(&repo, cli.repo.as_deref()).map_err(|e| e.to_string()))
}

fn execute_or_plan_mut_auto(
    cli: &Cli,
    repo: &mut RepoFile,
    txn: txn::Transaction,
    opts: ExecOpts<'_>,
) -> Result<(), String> {
    let ExecOpts {
        dry_run,
        yes,
        backend,
        purge,
        auto,
    } = opts;
    if txn.is_empty() {
        println!("nothing to do");
        return Ok(());
    }
    let spool = cli.spool.clone().unwrap_or_else(backend::default_spool);
    let state = state_dir(&cli.state);
    let be = pick_backend(
        if dry_run { Some("dry-run") } else { backend },
        spool,
        purge,
        dry_run,
    )?;
    if cli.json {
        println!("{}", txn.render_json());
    } else {
        print!("{}", txn.render());
    }
    journal::append(&state, be.name(), &txn, !dry_run).map_err(|e| format!("journal: {e}"))?;
    if dry_run {
        eprintln!("dry-run: nothing executed");
        return Ok(());
    }
    if !confirm(&txn, yes) {
        eprintln!("aborted");
        return Ok(());
    }
    pkg::execute(be.as_ref(), repo, &txn).map_err(|e| e.to_string())?;
    // roots stay manual; everything else newly installed is auto
    for name in auto {
        repo.mark_auto(name);
    }
    for op in &txn.ops {
        if let txn::Op::Install { name, .. } = op {
            if !auto.iter().any(|a| a == name) {
                repo.mark_manual(name);
            }
        }
    }
    if cli.json {
        println!(
            "{}",
            serde_json::json!({"executed": true, "backend": be.name()})
        );
    } else {
        println!("done (backend: {})", be.name());
    }
    Ok(())
}

fn cmd_search(cli: &Cli, query: &str) -> Result<(), String> {
    let repo = pkg::load_repo(cli.repo.as_deref()).map_err(|e| e.to_string())?;
    let q = query.to_lowercase();
    let mut hits: Vec<serde_json::Value> = Vec::new();
    for p in repo.candidates.iter().chain(repo.installed.iter()) {
        if p.name.to_lowercase().contains(&q) || p.description.to_lowercase().contains(&q) {
            hits.push(serde_json::json!({
                "name": p.name, "version": p.version, "arch": p.arch,
                "description": p.description, "installed": p.installed,
            }));
        }
    }
    if cli.json {
        println!("{}", serde_json::json!({"results": hits}));
    } else {
        for h in &hits {
            let inst = if h["installed"].as_bool().unwrap_or(false) {
                " [installed]"
            } else {
                ""
            };
            println!(
                "{} {}{} — {}",
                h["name"].as_str().unwrap_or(""),
                h["version"].as_str().unwrap_or(""),
                inst,
                h["description"].as_str().unwrap_or("")
            );
        }
        eprintln!("{} result(s)", hits.len());
    }
    Ok(())
}

fn cmd_info(cli: &Cli, name: &str) -> Result<(), String> {
    let repo = pkg::load_repo(cli.repo.as_deref()).map_err(|e| e.to_string())?;
    let p = repo
        .candidates
        .iter()
        .chain(repo.installed.iter())
        .find(|p| p.name == name)
        .ok_or_else(|| format!("package not found: {name}"))?;
    if cli.json {
        println!(
            "{}",
            serde_json::json!({
                "name": p.name, "version": p.version, "arch": p.arch,
                "description": p.description, "depends": p.depends,
                "provides": p.provides, "conflicts": p.conflicts,
                "installed": p.installed, "files": p.files.len(),
            })
        );
    } else {
        println!("Name:        {}", p.name);
        println!("Version:     {}", p.version);
        println!("Arch:        {}", p.arch);
        println!("Installed:   {}", p.installed);
        println!("Description: {}", p.description);
        println!("Depends:     {}", p.depends.join(", "));
        if !p.provides.is_empty() {
            println!("Provides:    {}", p.provides.join(", "));
        }
    }
    Ok(())
}

fn cmd_list(cli: &Cli) -> Result<(), String> {
    let repo = pkg::load_repo(cli.repo.as_deref()).map_err(|e| e.to_string())?;
    if cli.json {
        let v: Vec<_> = repo
            .installed
            .iter()
            .map(|p| serde_json::json!({"name": p.name, "version": p.version}))
            .collect();
        println!("{}", serde_json::json!({"installed": v}));
    } else {
        for p in &repo.installed {
            println!("{} {}", p.name, p.version);
        }
        eprintln!("{} installed", repo.installed.len());
    }
    Ok(())
}

fn cmd_hold(cli: &Cli, name: &str, hold: bool) -> Result<(), String> {
    let mut repo = pkg::load_repo(cli.repo.as_deref()).map_err(|e| e.to_string())?;
    if repo.installed(name).is_none() {
        return Err(format!("package not installed: {name}"));
    }
    repo.held.retain(|h| h != name);
    if hold {
        repo.held.push(name.to_string());
    }
    pkg::save_repo(&repo, cli.repo.as_deref()).map_err(|e| e.to_string())?;
    println!("{} {}", if hold { "held" } else { "unheld" }, name);
    Ok(())
}

fn cmd_journal(cli: &Cli, last: usize) -> Result<(), String> {
    let state = state_dir(&cli.state);
    let recs = journal::tail(&state, last).map_err(|e| e.to_string())?;
    if cli.json {
        println!("{}", serde_json::json!({"records": recs}));
    } else {
        for r in &recs {
            let ops = r
                .ops
                .iter()
                .map(|o| match o {
                    journal::OpJson::Install { name, .. } => format!("+{name}"),
                    journal::OpJson::Upgrade { name, .. } => format!("^{name}"),
                    journal::OpJson::Remove { name } => format!("-{name}"),
                    journal::OpJson::Autoremove { name } => format!("--{name}"),
                })
                .collect::<Vec<_>>()
                .join(" ");
            println!(
                "{} [{}] {} {}",
                r.ts,
                r.backend,
                if r.executed { "exec" } else { "plan" },
                ops
            );
        }
        if recs.is_empty() {
            println!("(journal empty)");
        }
    }
    Ok(())
}

fn cmd_backends(cli: &Cli) -> Result<(), String> {
    let spool = cli.spool.clone().unwrap_or_else(backend::default_spool);
    let rows = [
        (BackendKind::DryRun, "dry-run"),
        (BackendKind::Dpkg, "dpkg"),
        (BackendKind::Pacman, "pacman"),
        (BackendKind::Apt, "apt"),
    ];
    if cli.json {
        let v: Vec<_> = rows
            .iter()
            .map(|(k, n)| {
                let b = backend::make_backend(*k, spool.clone(), false);
                serde_json::json!({"name": n, "available": b.available()})
            })
            .collect();
        println!("{}", serde_json::json!({"backends": v}));
    } else {
        for (k, n) in rows {
            let b = backend::make_backend(k, spool.clone(), false);
            println!(
                "{n:<8} {}",
                if b.available() {
                    "available"
                } else {
                    "unavailable"
                }
            );
        }
    }
    Ok(())
}
