//! `openlogi workspace` CLI — agent-first with optional direct fallback,
//! deterministic exit codes (`0..=6`), and machine-readable `--json` output.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Result;
use clap::{Args, Subcommand, ValueEnum};
use openlogi_ipc::{AgentClient, ClientKind};
use openlogi_workspaces::engine::WorkspaceManager;
use openlogi_workspaces::host_platform;
use openlogi_workspaces::store::WorkspaceStore;
use openlogi_workspaces_core::legacy_import::parse_legacy_profile_json;
use openlogi_workspaces_core::profile::{WorkspaceProfile, WorkspaceProfileSummary};
use openlogi_workspaces_core::restore::RestoreScope;
use openlogi_workspaces_core::wire::{CaptureSelector, WorkspaceError};
use serde::Serialize;
use tarpc::context;
use uuid::Uuid;

/// Exit codes matching the native Workspaces CLI contract.
pub const EXIT_OK: u8 = 0;
/// Generic runtime / I/O failure.
pub const EXIT_RUNTIME: u8 = 1;
/// Usage or validation error.
pub const EXIT_USAGE: u8 = 2;
/// Requested profile/entity not found.
pub const EXIT_NOT_FOUND: u8 = 3;
/// Accessibility permission required.
pub const EXIT_PERMISSION: u8 = 4;
/// `--via app` requested, but `openlogi-agent` is not reachable.
pub const EXIT_AGENT_NOT_RUNNING: u8 = 5;
/// Partial restore or verify mismatch.
pub const EXIT_PARTIAL_OR_MISMATCH: u8 = 6;

/// Transport mode for `openlogi workspace`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub enum ViaMode {
    /// Prefer the running agent; fall back to direct local execution.
    #[default]
    Auto,
    /// Require the running `openlogi-agent` over IPC (exit `5` if unavailable).
    App,
    /// Access the local store and OS APIs directly without IPC.
    Direct,
}

/// Top-level arguments for `openlogi workspace`.
#[derive(Debug, Args)]
pub struct WorkspaceArgs {
    /// Emit structured JSON envelope output.
    #[arg(long, global = true)]
    pub json: bool,
    /// Transport mode (`auto`, `app`, or `direct`).
    #[arg(long, value_enum, default_value_t = ViaMode::Auto, global = true)]
    pub via: ViaMode,
    /// Workspace subcommand.
    #[command(subcommand)]
    pub command: WorkspaceCmd,
}

/// `openlogi workspace` subcommands.
#[derive(Debug, Subcommand)]
pub enum WorkspaceCmd {
    /// Show Workspace subsystem status (Accessibility, SkyLight, profile count, displays).
    Status,
    /// Run SkyLight & Accessibility health diagnostics.
    Doctor,
    /// List live macOS Spaces per display in Mission Control order.
    Spaces,
    /// List live open windows (AX titles, frames, and Space IDs).
    Windows,
    /// Manage saved Workspace profiles.
    #[command(subcommand)]
    Profile(ProfileCmd),
    /// Capture live windows into a new Workspace profile.
    Capture {
        /// Name for the captured profile.
        name: String,
        /// Optional app bundle ID / name filters (repeatable).
        #[arg(long = "app")]
        apps: Vec<String>,
        /// Optional 1-based Desktop filters (repeatable).
        #[arg(long = "desktop")]
        desktops: Vec<u32>,
        /// Optional monitor UUID / name filters (repeatable).
        #[arg(long = "monitor")]
        monitors: Vec<String>,
    },
    /// Preview a dry-run restore plan for a profile.
    Plan {
        /// Profile UUID or case-insensitive name.
        profile: String,
        /// Optional monitor filter.
        #[arg(long = "monitor")]
        monitors: Vec<String>,
        /// Optional 1-based Desktop filter.
        #[arg(long = "desktop")]
        desktops: Vec<u32>,
        /// Optional app filter.
        #[arg(long = "app")]
        apps: Vec<String>,
    },
    /// Restore a saved Workspace profile.
    Run {
        /// Profile UUID or case-insensitive name.
        profile: String,
        /// Plan and report steps without mutating windows.
        #[arg(long)]
        dry_run: bool,
        /// Optional monitor filter.
        #[arg(long = "monitor")]
        monitors: Vec<String>,
        /// Optional 1-based Desktop filter.
        #[arg(long = "desktop")]
        desktops: Vec<u32>,
        /// Optional app filter.
        #[arg(long = "app")]
        apps: Vec<String>,
    },
    /// Verify live desktop windows against a saved profile.
    Verify {
        /// Profile UUID or case-insensitive name.
        profile: String,
    },
    /// Import legacy Windows Manager profiles from Application Support.
    ImportLegacy {
        /// Optional path to a legacy WindowsManager directory.
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

/// `openlogi workspace profile` subcommands.
#[derive(Debug, Subcommand)]
pub enum ProfileCmd {
    /// List all saved Workspace profiles.
    List,
    /// Show full JSON/details of one profile.
    Show {
        /// Profile UUID or case-insensitive name.
        profile: String,
    },
    /// Soft-delete a profile (moves to trash; requires `--yes`).
    Delete {
        /// Profile UUID or case-insensitive name.
        profile: String,
        /// Confirm destructive deletion.
        #[arg(long)]
        yes: bool,
    },
    /// Restore a previously soft-deleted profile from trash by UUID.
    Restore {
        /// Profile UUID.
        id: Uuid,
    },
    /// Export a profile as JSON to stdout.
    Export {
        /// Profile UUID or case-insensitive name.
        profile: String,
    },
    /// Import a profile from a native or legacy Windows Manager JSON file.
    Import {
        /// Path to the JSON file.
        file: PathBuf,
    },
}

#[derive(Debug, Serialize)]
struct JsonEnvelope<T: Serialize> {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    exit_code: u8,
}

enum Backend {
    Agent(AgentClient),
    Direct(WorkspaceManager),
}

/// Map a [`WorkspaceError`] to its documented CLI exit code.
#[must_use]
pub const fn exit_code_for_error(err: &WorkspaceError) -> u8 {
    match err {
        WorkspaceError::PermissionDenied => EXIT_PERMISSION,
        WorkspaceError::NotFound(_) => EXIT_NOT_FOUND,
        WorkspaceError::InvalidInput(_) => EXIT_USAGE,
        WorkspaceError::UnsupportedPlatform
        | WorkspaceError::RunAlreadyInProgress
        | WorkspaceError::Runtime(_) => EXIT_RUNTIME,
    }
}

/// Build a [`RestoreScope`] from optional CLI filters.
#[must_use]
pub fn build_scope(monitors: Vec<String>, desktops: Vec<u32>, apps: Vec<String>) -> RestoreScope {
    RestoreScope {
        monitors,
        desktops,
        apps,
    }
}

/// Build [`CaptureSelector`]s from optional CLI flags.
#[must_use]
pub fn build_selectors(
    apps: Vec<String>,
    desktops: Vec<u32>,
    monitors: Vec<String>,
) -> Vec<CaptureSelector> {
    let mut out = Vec::new();
    for a in apps {
        out.push(CaptureSelector::App(a));
    }
    for d in desktops {
        out.push(CaptureSelector::Desktop(d));
    }
    for m in monitors {
        out.push(CaptureSelector::Monitor(m));
    }
    out
}

/// Entry point for `openlogi workspace`.
pub async fn run(args: WorkspaceArgs) -> Result<ExitCode> {
    let backend = match open_backend(args.via).await {
        Ok(b) => b,
        Err((code, msg)) => {
            emit_error(args.json, code, &msg);
            return Ok(ExitCode::from(code));
        }
    };

    let code = match args.command {
        WorkspaceCmd::Status | WorkspaceCmd::Doctor => cmd_status(&backend, args.json).await,
        WorkspaceCmd::Spaces => cmd_spaces(&backend, args.json).await,
        WorkspaceCmd::Windows => cmd_windows(&backend, args.json).await,
        WorkspaceCmd::Profile(sub) => cmd_profile(&backend, sub, args.json).await,
        WorkspaceCmd::Capture {
            name,
            apps,
            desktops,
            monitors,
        } => {
            let selectors = build_selectors(apps, desktops, monitors);
            cmd_capture(&backend, name, selectors, args.json).await
        }
        WorkspaceCmd::Plan {
            profile,
            monitors,
            desktops,
            apps,
        } => {
            let scope = build_scope(monitors, desktops, apps);
            cmd_plan(&backend, &profile, scope, args.json).await
        }
        WorkspaceCmd::Run {
            profile,
            dry_run,
            monitors,
            desktops,
            apps,
        } => {
            let scope = build_scope(monitors, desktops, apps);
            cmd_run(&backend, &profile, scope, dry_run, args.json).await
        }
        WorkspaceCmd::Verify { profile } => cmd_verify(&backend, &profile, args.json).await,
        WorkspaceCmd::ImportLegacy { dir } => cmd_import_legacy(&backend, dir, args.json).await,
    };
    Ok(ExitCode::from(code))
}

async fn open_backend(via: ViaMode) -> Result<Backend, (u8, String)> {
    match via {
        ViaMode::App => match openlogi_ipc::client::connect_as(ClientKind::Cli).await {
            Ok(client) => Ok(Backend::Agent(client)),
            Err(e) => Err((
                EXIT_AGENT_NOT_RUNNING,
                format!("openlogi-agent is not running: {e}"),
            )),
        },
        ViaMode::Direct => direct_backend(),
        ViaMode::Auto => {
            if let Ok(client) = openlogi_ipc::client::connect_as(ClientKind::Cli).await {
                Ok(Backend::Agent(client))
            } else {
                direct_backend()
            }
        }
    }
}

fn direct_backend() -> Result<Backend, (u8, String)> {
    let store = WorkspaceStore::default_for_openlogi()
        .map_err(|e| (EXIT_RUNTIME, format!("failed to open workspace store: {e}")))?;
    Ok(Backend::Direct(WorkspaceManager::new(
        store,
        host_platform(),
    )))
}

async fn resolve_profile_id(backend: &Backend, query: &str) -> Result<Uuid, WorkspaceError> {
    if let Ok(uuid) = Uuid::parse_str(query) {
        return Ok(uuid);
    }
    let list = list_profiles(backend).await?;
    let lower = query.to_ascii_lowercase();
    list.into_iter()
        .find(|p| p.name.to_ascii_lowercase() == lower)
        .map(|p| p.id)
        .ok_or_else(|| WorkspaceError::NotFound(format!("profile '{query}' not found")))
}

async fn list_profiles(backend: &Backend) -> Result<Vec<WorkspaceProfileSummary>, WorkspaceError> {
    match backend {
        Backend::Agent(c) => c
            .workspace_profiles_list(context::current())
            .await
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))?,
        Backend::Direct(m) => m
            .store()
            .list_profile_summaries()
            .map_err(|e| WorkspaceError::Runtime(e.to_string())),
    }
}

async fn cmd_status(backend: &Backend, json: bool) -> u8 {
    let snap = match backend {
        Backend::Agent(c) => match c.workspace_status(context::current()).await {
            Ok(s) => *s,
            Err(e) => {
                emit_error(json, EXIT_RUNTIME, &e.to_string());
                return EXIT_RUNTIME;
            }
        },
        Backend::Direct(m) => openlogi_workspaces_core::wire::WorkspaceSnapshot {
            accessibility_granted: m.platform().accessibility_granted(),
            skylight: m.platform().skylight_health(),
            data_revision: 1,
            profiles: m.store().list_profile_summaries().unwrap_or_default(),
            active_run: None,
            last_restored_profile: None,
            active_virtual_workspace: None,
            live_displays: m.platform().live_displays().unwrap_or_default(),
        },
    };

    if json {
        emit_ok(true, &snap);
    } else {
        println!(
            "Accessibility: {}\nSkyLight: {:?} (read_spaces={}, move_windows={})\nProfiles: {}\nDisplays: {}",
            if snap.accessibility_granted {
                "granted"
            } else {
                "denied"
            },
            snap.skylight.overall,
            snap.skylight.can_read_spaces,
            snap.skylight.can_move_windows,
            snap.profiles.len(),
            snap.live_displays.len(),
        );
    }
    EXIT_OK
}

async fn cmd_spaces(backend: &Backend, json: bool) -> u8 {
    let res = match backend {
        Backend::Agent(c) => c
            .workspace_spaces(context::current())
            .await
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))
            .and_then(|r| r),
        Backend::Direct(m) => m
            .platform()
            .display_spaces()
            .map_err(|e| WorkspaceError::Runtime(e.to_string())),
    };
    match res {
        Ok(spaces) => {
            if json {
                emit_ok(true, &spaces);
            } else {
                for ds in &spaces {
                    println!(
                        "Display {} ({} spaces, active={})",
                        ds.display_identifier,
                        ds.spaces.len(),
                        ds.current_space_id
                    );
                }
            }
            EXIT_OK
        }
        Err(e) => {
            let code = exit_code_for_error(&e);
            emit_error(json, code, &format!("{e:?}"));
            code
        }
    }
}

async fn cmd_windows(backend: &Backend, json: bool) -> u8 {
    let res = match backend {
        Backend::Agent(c) => c
            .workspace_windows_list(context::current())
            .await
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))
            .and_then(|r| r),
        Backend::Direct(m) => m
            .platform()
            .live_windows()
            .map_err(|e| WorkspaceError::Runtime(e.to_string())),
    };
    match res {
        Ok(wins) => {
            if json {
                emit_ok(true, &wins);
            } else {
                for w in &wins {
                    println!(
                        "#{} [{}] {} ({:.0}x{:.0} @ {:.0},{:.0})",
                        w.window_id,
                        w.app.name,
                        w.title.as_deref().unwrap_or(""),
                        w.frame.width,
                        w.frame.height,
                        w.frame.x,
                        w.frame.y
                    );
                }
            }
            EXIT_OK
        }
        Err(e) => {
            let code = exit_code_for_error(&e);
            emit_error(json, code, &format!("{e:?}"));
            code
        }
    }
}

async fn cmd_profile(backend: &Backend, sub: ProfileCmd, json: bool) -> u8 {
    match sub {
        ProfileCmd::List => cmd_profile_list(backend, json).await,
        ProfileCmd::Show { profile } | ProfileCmd::Export { profile } => {
            cmd_profile_show(backend, &profile, json).await
        }
        ProfileCmd::Delete { profile, yes } => cmd_profile_delete(backend, &profile, yes, json).await,
        ProfileCmd::Restore { id } => cmd_profile_restore(backend, id, json).await,
        ProfileCmd::Import { file } => cmd_profile_import(backend, &file, json).await,
    }
}

async fn cmd_profile_list(backend: &Backend, json: bool) -> u8 {
    match list_profiles(backend).await {
        Ok(list) => {
            if json {
                emit_ok(true, &list);
            } else if list.is_empty() {
                println!("No workspace profiles saved.");
            } else {
                for p in &list {
                    println!("{}  {}  ({} windows)", p.id, p.name, p.window_count);
                }
            }
            EXIT_OK
        }
        Err(e) => report_ws_error(json, &e),
    }
}

async fn cmd_profile_show(backend: &Backend, profile: &str, json: bool) -> u8 {
    let id = match resolve_profile_id(backend, profile).await {
        Ok(id) => id,
        Err(e) => return report_ws_error(json, &e),
    };
    let res = match backend {
        Backend::Agent(c) => c
            .workspace_profile_get(context::current(), id)
            .await
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))
            .and_then(|r| r.map(|b| *b)),
        Backend::Direct(m) => m
            .store()
            .load_profile(id)
            .map_err(|e| WorkspaceError::NotFound(e.to_string())),
    };
    match res {
        Ok(p) => {
            if json {
                emit_ok(true, &p);
            } else if let Ok(pretty) = serde_json::to_string_pretty(&p) {
                println!("{pretty}");
            }
            EXIT_OK
        }
        Err(e) => report_ws_error(json, &e),
    }
}

async fn cmd_profile_delete(backend: &Backend, profile: &str, yes: bool, json: bool) -> u8 {
    if !yes {
        emit_error(
            json,
            EXIT_USAGE,
            "refusing to delete profile without --yes",
        );
        return EXIT_USAGE;
    }
    let id = match resolve_profile_id(backend, profile).await {
        Ok(id) => id,
        Err(e) => return report_ws_error(json, &e),
    };
    let res = match backend {
        Backend::Agent(c) => c
            .workspace_profile_delete(context::current(), id)
            .await
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))
            .and_then(|r| r),
        Backend::Direct(m) => m
            .store()
            .delete_profile_to_trash(id)
            .map_err(|e| WorkspaceError::NotFound(e.to_string())),
    };
    match res {
        Ok(()) => {
            if json {
                emit_ok(true, &id);
            } else {
                println!("Moved profile {id} to trash.");
            }
            EXIT_OK
        }
        Err(e) => report_ws_error(json, &e),
    }
}

async fn cmd_profile_restore(backend: &Backend, id: Uuid, json: bool) -> u8 {
    let res = match backend {
        Backend::Agent(c) => c
            .workspace_profile_restore_deleted(context::current(), id)
            .await
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))
            .and_then(|r| r.map(|b| *b)),
        Backend::Direct(m) => m
            .store()
            .restore_deleted_profile(id)
            .map_err(|e| WorkspaceError::NotFound(e.to_string())),
    };
    match res {
        Ok(p) => {
            if json {
                emit_ok(true, &p);
            } else {
                println!("Restored profile '{}' ({}).", p.name, p.id);
            }
            EXIT_OK
        }
        Err(e) => report_ws_error(json, &e),
    }
}

async fn cmd_profile_import(backend: &Backend, file: &PathBuf, json: bool) -> u8 {
    let raw = match std::fs::read_to_string(file) {
        Ok(s) => s,
        Err(e) => {
            emit_error(
                json,
                EXIT_RUNTIME,
                &format!("failed to read {}: {e}", file.display()),
            );
            return EXIT_RUNTIME;
        }
    };
    let res = match backend {
        Backend::Agent(c) => c
            .workspace_profile_import(context::current(), raw)
            .await
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))
            .and_then(|r| r.map(|b| *b)),
        Backend::Direct(m) => {
            let parsed: Result<WorkspaceProfile, WorkspaceError> =
                serde_json::from_str::<WorkspaceProfile>(&raw)
                    .or_else(|_| {
                        parse_legacy_profile_json(raw.as_bytes()).map_err(|e| {
                            serde_json::Error::io(std::io::Error::other(e.to_string()))
                        })
                    })
                    .map_err(|e| WorkspaceError::InvalidInput(e.to_string()));
            parsed.and_then(|p| {
                m.store()
                    .save_profile(&p)
                    .map_err(|e| WorkspaceError::Runtime(e.to_string()))?;
                Ok(p)
            })
        }
    };
    match res {
        Ok(p) => {
            if json {
                emit_ok(true, &p);
            } else {
                println!("Imported profile '{}' ({}).", p.name, p.id);
            }
            EXIT_OK
        }
        Err(e) => report_ws_error(json, &e),
    }
}

async fn cmd_capture(
    backend: &Backend,
    name: String,
    selectors: Vec<CaptureSelector>,
    json: bool,
) -> u8 {
    let res = match backend {
        Backend::Agent(c) => c
            .workspace_profile_capture(context::current(), name, selectors)
            .await
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))
            .and_then(|r| r.map(|b| *b)),
        Backend::Direct(m) => {
            let now_ms = i64::try_from(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis(),
            )
            .unwrap_or(i64::MAX);
            m.capture_profile(name, &selectors, now_ms)
        }
    };
    match res {
        Ok(p) => {
            if json {
                emit_ok(true, &p);
            } else {
                println!(
                    "Captured workspace '{}' ({}) with {} windows.",
                    p.name,
                    p.id,
                    p.windows.len()
                );
            }
            EXIT_OK
        }
        Err(e) => report_ws_error(json, &e),
    }
}

async fn cmd_plan(backend: &Backend, query: &str, scope: RestoreScope, json: bool) -> u8 {
    let id = match resolve_profile_id(backend, query).await {
        Ok(id) => id,
        Err(e) => return report_ws_error(json, &e),
    };
    let res = match backend {
        Backend::Agent(c) => c
            .workspace_profile_plan(context::current(), id, scope)
            .await
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))
            .and_then(|r| r.map(|b| *b)),
        Backend::Direct(m) => m.plan_restore(id, &scope),
    };
    match res {
        Ok(plan) => {
            if json {
                emit_ok(true, &plan);
            } else {
                println!(
                    "Plan for '{}' ({} steps, {} warnings)",
                    plan.profile_name,
                    plan.steps.len(),
                    plan.warnings.len()
                );
            }
            EXIT_OK
        }
        Err(e) => report_ws_error(json, &e),
    }
}

async fn cmd_run(
    backend: &Backend,
    query: &str,
    scope: RestoreScope,
    dry_run: bool,
    json: bool,
) -> u8 {
    let id = match resolve_profile_id(backend, query).await {
        Ok(id) => id,
        Err(e) => return report_ws_error(json, &e),
    };
    let res = match backend {
        Backend::Agent(c) => c
            .workspace_profile_run(context::current(), id, scope, dry_run)
            .await
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))
            .and_then(|r| r.map(|b| *b)),
        Backend::Direct(m) => m.run_profile(id, scope, dry_run, |_| {}).await,
    };
    match res {
        Ok(report) => {
            use openlogi_workspaces_core::restore::StepOutcomeKind;
            let succeeded = report
                .steps
                .iter()
                .filter(|s| s.outcome == StepOutcomeKind::Succeeded)
                .count();
            let skipped = report
                .steps
                .iter()
                .filter(|s| s.outcome == StepOutcomeKind::Skipped)
                .count();
            let failed = report
                .steps
                .iter()
                .filter(|s| s.outcome == StepOutcomeKind::Failed)
                .count();
            let code = if report.cancelled || failed > 0 {
                EXIT_PARTIAL_OR_MISMATCH
            } else {
                EXIT_OK
            };
            if json {
                let env = JsonEnvelope {
                    ok: code == EXIT_OK,
                    data: Some(&report),
                    error: None,
                    exit_code: code,
                };
                if let Ok(s) = serde_json::to_string(&env) {
                    println!("{s}");
                }
            } else {
                println!(
                    "Restored '{}': {succeeded} ok, {skipped} skipped, {failed} failed (settled={})",
                    report.profile_name, report.settled_windows
                );
            }
            code
        }
        Err(e) => report_ws_error(json, &e),
    }
}

async fn cmd_verify(backend: &Backend, query: &str, json: bool) -> u8 {
    let id = match resolve_profile_id(backend, query).await {
        Ok(id) => id,
        Err(e) => return report_ws_error(json, &e),
    };
    let res = match backend {
        Backend::Agent(c) => c
            .workspace_profile_verify(context::current(), id)
            .await
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))
            .and_then(|r| r.map(|b| *b)),
        Backend::Direct(m) => m.verify_profile(id),
    };
    match res {
        Ok(report) => {
            let code = if report.all_matched {
                EXIT_OK
            } else {
                EXIT_PARTIAL_OR_MISMATCH
            };
            if json {
                let env = JsonEnvelope {
                    ok: report.all_matched,
                    data: Some(&report),
                    error: None,
                    exit_code: code,
                };
                if let Ok(s) = serde_json::to_string(&env) {
                    println!("{s}");
                }
            } else {
                println!(
                    "Verify {}: {} ({} windows checked)",
                    report.profile_id,
                    if report.all_matched {
                        "MATCHED"
                    } else {
                        "DRIFTED"
                    },
                    report.windows.len()
                );
            }
            code
        }
        Err(e) => report_ws_error(json, &e),
    }
}

async fn cmd_import_legacy(backend: &Backend, dir: Option<PathBuf>, json: bool) -> u8 {
    let res = match backend {
        Backend::Agent(c) => c
            .workspace_import_legacy(context::current(), dir)
            .await
            .map_err(|e| WorkspaceError::Runtime(e.to_string()))
            .and_then(|r| r),
        Backend::Direct(m) => {
            let source = dir.or_else(|| {
                std::env::var_os("HOME")
                    .map(|h| PathBuf::from(h).join("Library/Application Support/WindowsManager"))
            });
            match source {
                Some(path) => m
                    .store()
                    .import_legacy_dir(&path, &std::collections::HashSet::new())
                    .map(|r| r.profiles_imported)
                    .map_err(|e| WorkspaceError::Runtime(e.to_string())),
                None => Err(WorkspaceError::NotFound(
                    "legacy WindowsManager directory not found".into(),
                )),
            }
        }
    };
    match res {
        Ok(count) => {
            if json {
                emit_ok(true, &count);
            } else {
                println!("Imported {count} legacy profile(s).");
            }
            EXIT_OK
        }
        Err(e) => report_ws_error(json, &e),
    }
}

fn report_ws_error(json: bool, err: &WorkspaceError) -> u8 {
    let code = exit_code_for_error(err);
    emit_error(json, code, &format!("{err:?}"));
    code
}

fn emit_ok<T: Serialize>(json: bool, data: &T) {
    if json {
        let env = JsonEnvelope {
            ok: true,
            data: Some(data),
            error: None,
            exit_code: EXIT_OK,
        };
        if let Ok(s) = serde_json::to_string(&env) {
            println!("{s}");
        }
    }
}

fn emit_error(json: bool, code: u8, message: &str) {
    if json {
        let env: JsonEnvelope<()> = JsonEnvelope {
            ok: false,
            data: None,
            error: Some(message.to_owned()),
            exit_code: code,
        };
        if let Ok(s) = serde_json::to_string(&env) {
            println!("{s}");
        }
    } else {
        eprintln!("error: {message}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_match_contract() {
        assert_eq!(exit_code_for_error(&WorkspaceError::PermissionDenied), 4);
        assert_eq!(
            exit_code_for_error(&WorkspaceError::NotFound("x".into())),
            3
        );
        assert_eq!(
            exit_code_for_error(&WorkspaceError::InvalidInput("x".into())),
            2
        );
        assert_eq!(
            exit_code_for_error(&WorkspaceError::RunAlreadyInProgress),
            1
        );
    }

    #[test]
    fn scope_and_selectors_preserve_filters() {
        let scope = build_scope(vec!["MAIN".into()], vec![2], vec!["Safari".into()]);
        assert_eq!(scope.monitors, vec!["MAIN"]);
        assert_eq!(scope.desktops, vec![2]);
        assert_eq!(scope.apps, vec!["Safari"]);

        let sels = build_selectors(vec!["Safari".into()], vec![1], vec!["MAIN".into()]);
        assert_eq!(sels.len(), 3);
    }
}
