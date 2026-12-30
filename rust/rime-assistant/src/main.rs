mod ai;
mod checkpoints;
mod console;
mod conversation;
mod i18n;
mod lua_process;
mod preferences;
mod proposal;
mod providers;
mod render;
mod setup;
mod skills;
mod testing;
#[cfg(test)]
mod tests;
mod tui;
mod ui;
mod workspace;

use anyhow::{ensure, Context, Result};
use clap::{parser::ValueSource, CommandFactory, FromArgMatches, Parser, Subcommand};
use std::path::PathBuf;
use workspace::Workspace;

#[derive(Parser)]
#[command(
    version,
    about = "Rime AI schema workbench: copy → propose → review → test → export. Never overwrites live sources."
)]
struct Cli {
    /// Workspace for scripting/fast resume. Omit to choose directories in the TUI.
    #[arg(long, global = true)]
    workspace: Option<PathBuf>,
    /// Test tools directory containing schema_tester.lua and Lua runtime (auto-detected).
    #[arg(long, global = true)]
    runtime: Option<PathBuf>,
    #[arg(long, global = true)]
    lua: Option<PathBuf>,
    #[arg(long, global = true, default_value_t = 120)]
    timeout: u64,
    #[command(subcommand)]
    command: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    /// Snapshot source directories. Destination must not already exist.
    Init {
        #[arg(long)]
        user: PathBuf,
        #[arg(long)]
        shared: PathBuf,
    },
    /// Open interactive setup/workbench; no command-line paths required.
    Tui {
        #[command(flatten)]
        ai: ai::AiOptions,
    },
    /// Send bounded source context to AI and save an unapplied proposal.
    Ai {
        #[arg(long)]
        request: String,
        #[command(flatten)]
        ai: ai::AiOptions,
    },
    /// Show the pending proposal and its acceptance tests.
    Review,
    /// Apply the reviewed proposal to work/user, never to original sources.
    Apply,
    /// Show persistent changes against the original snapshot.
    Diff,
    /// Remove disposable runs/ copies only; keep drafts, snapshots and reports.
    CleanCache {
        /// Confirm deletion of the current workspace's test cache.
        #[arg(long)]
        yes: bool,
    },
    /// Deploy and test a fresh copy. Lua/plugins run with your OS permissions.
    Test {
        #[arg(long, hide = true)]
        baseline: bool,
        #[arg(long)]
        trust_code: bool,
    },
    /// Export only after a passing acceptance run bound to current files and suite.
    Export {
        #[arg(long)]
        output: PathBuf,
    },
}

fn runtime(explicit: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(path) = explicit {
        return Ok(path.canonicalize()?);
    }
    let exe = std::env::current_exe()?;
    if let Some(parent) = exe.parent() {
        if parent.join("schema_tester.lua").is_file() {
            return Ok(parent.to_path_buf());
        }
    }
    let cwd = std::env::current_dir()?;
    ensure!(
        cwd.join("schema_tester.lua").is_file(),
        "cannot find test tools; specify --runtime pointing to the directory containing schema_tester.lua"
    );
    Ok(cwd)
}

fn default_workspace() -> Result<PathBuf> {
    let preferred = preferences::workspaces_dir()?.join("default");
    if preferred.join("workspace.json").is_file() {
        return Ok(preferred);
    }
    let hidden = PathBuf::from(".rime-assistant");
    if hidden.join("workspace.json").is_file() {
        Ok(hidden) // Existing workspaces are never moved implicitly.
    } else if hidden.join("workspace/workspace.json").is_file() {
        Ok(hidden.join("workspace"))
    } else {
        Ok(preferred)
    }
}

fn main() -> Result<()> {
    let matches = Cli::command().get_matches();
    let cli = Cli::from_arg_matches(&matches)?;
    if cli.command.is_none() || matches!(cli.command, Some(Action::Tui { .. })) {
        let (ai, explicit_base, explicit_model) = if let Some(Action::Tui { ai }) = cli.command {
            let args = matches.subcommand_matches("tui").unwrap();
            (
                ai,
                args.value_source("base_url") != Some(ValueSource::DefaultValue),
                args.value_source("model").is_some(),
            )
        } else {
            let defaults = Cli::parse_from(["rime-assistant", "tui"]);
            let Some(Action::Tui { ai }) = defaults.command else {
                unreachable!()
            };
            (
                ai,
                std::env::var_os("RIME_AI_BASE_URL").is_some(),
                std::env::var_os("RIME_AI_MODEL").is_some_and(|value| !value.is_empty()),
            )
        };
        return setup::start(setup::Startup {
            workspace: cli.workspace,
            runtime: cli.runtime,
            lua: cli.lua,
            ai,
            explicit_base,
            explicit_model,
            timeout: cli.timeout,
        });
    }
    let default_root = if cli.workspace.is_none() {
        Some(default_workspace()?)
    } else {
        None
    };
    let root = cli
        .workspace
        .as_deref()
        .or(default_root.as_deref())
        .unwrap();
    if let Some(Action::Init { user, shared }) = &cli.command {
        if cli.workspace.is_none() {
            std::fs::create_dir_all(root.parent().context("workspace parent")?)?;
        }
        let ws = Workspace::init(root, user, shared)?;
        println!("Workspace ready: {}\nSources were copied, not modified.\nNext: rime-assistant --workspace \"{}\" tui", ui::display_path(&ws.root), ui::display_path(&ws.root));
        return Ok(());
    }
    let ws =
        Workspace::open(root).context("open workspace (first run init --user DIR --shared DIR)")?;
    match cli.command {
        Some(Action::Init { .. }) => unreachable!(),
        Some(Action::Review) => println!("{}", proposal::Proposal::load(&ws)?.preview(&ws)?),
        Some(Action::Apply) => {
            proposal::Proposal::load(&ws)?.apply(&ws)?;
            println!("Applied to copied work/user only; run test next.");
        }
        Some(Action::Diff) => println!("{}", ws.diff()?),
        Some(Action::CleanCache { yes }) => {
            ensure!(
                yes,
                "This deletes runs/ only. Confirm with clean-cache --yes."
            );
            println!("{}", ws.clear_cache()?);
        }
        Some(Action::Export { output }) => {
            ws.export(&output)?;
            println!(
                "Exported accepted workspace to {}. Live data unchanged.",
                ui::display_path(&output)
            );
        }
        Some(Action::Test {
            baseline,
            trust_code,
        }) => {
            ensure!(trust_code, "Lua/plugins execute host code, NOT an OS sandbox. Review them and pass --trust-code.");
            let output = testing::run(
                &ws,
                &runtime(cli.runtime)?,
                cli.lua.as_deref(),
                baseline,
                cli.timeout,
            )?;
            println!("{output}");
            if baseline {
                let report: testing::Report =
                    serde_json::from_slice(&std::fs::read(ws.root.join("reports/baseline.json"))?)?;
                ensure!(report.passed, "baseline tests failed (see saved report)");
            } else {
                testing::require_pass(&ws)?;
            }
        }
        Some(Action::Ai { request, ai }) => println!(
            "{}",
            ai::propose(&ws, &runtime(cli.runtime)?, &ai, &request)?
        ),
        Some(Action::Tui { .. }) | None => unreachable!(),
    }
    Ok(())
}
