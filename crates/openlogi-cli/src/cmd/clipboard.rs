//! `openlogi clipboard` — clipboard history through the running agent.
//!
//! Every subcommand is one RPC to the agent: the encrypted store and its
//! Keychain key live there, so there is no direct-store fallback. Previews and
//! custom titles are printed only with `--show-contents`.

use std::future::Future;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Args, Subcommand};
use openlogi_core::clipboard::{
    ClearScope, ClipId, ClipSummary, ClipboardPage, ClipboardRuntimeStatus,
};
use openlogi_ipc::AgentClient;
use openlogi_ipc::client::ConnectError;
use serde::Serialize;
use serde_json::{Value, json};
use tarpc::client::RpcError;
use tarpc::context;

use crate::agent::{self, CallFailure};

#[cfg(test)]
mod tests;

#[derive(Debug, Subcommand)]
pub enum ClipboardCmd {
    /// List the newest clipboard items.
    List(ListOptions),
    /// Search the clipboard history.
    Search(SearchArgs),
    /// Copy an item back onto the system clipboard and close the panel.
    Copy(ItemArgs),
    /// Pin an item so it survives a clear.
    Pin(ItemArgs),
    /// Unpin an item.
    Unpin(ItemArgs),
    /// Delete one item.
    Delete(ItemArgs),
    /// Clear the history. Needs --yes; pinned items survive unless --all.
    Clear(ClearArgs),
    /// Pause recording of new copies.
    Pause(OutputArgs),
    /// Resume recording of new copies.
    Resume(OutputArgs),
    /// Show whether recording is enabled or paused, and what is stored.
    Status(OutputArgs),
    /// Import the history and pins of an installed Maccy (read-only copy).
    ImportMaccy(ImportArgs),
}

/// `--json` switch shared by every subcommand.
#[derive(Debug, Args)]
pub struct OutputArgs {
    /// Print the result as JSON.
    #[arg(long)]
    json: bool,
}

/// Listing options shared by `list` and `search`.
#[derive(Debug, Args)]
pub struct ListOptions {
    /// Maximum number of items to print (1 to 999).
    #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u32).range(1..=999))]
    limit: u32,
    /// Print each item's preview and custom title. Hidden by default.
    #[arg(long)]
    show_contents: bool,
    #[command(flatten)]
    output: OutputArgs,
}

#[derive(Debug, Args)]
pub struct SearchArgs {
    /// Text to match against the history, using the configured search mode.
    query: String,
    #[command(flatten)]
    options: ListOptions,
}

#[derive(Debug, Args)]
pub struct ItemArgs {
    /// Numeric id of the clipboard item, as printed by `list`.
    id: ClipId,
    #[command(flatten)]
    output: OutputArgs,
}

#[derive(Debug, Args)]
pub struct ImportArgs {
    /// Maccy's container directory, or a directory holding a copy of its
    /// `Storage.sqlite`. Defaults to ~/Library/Containers/org.p0deje.Maccy.
    #[arg(long, value_name = "DIR")]
    from: Option<PathBuf>,
    #[command(flatten)]
    output: OutputArgs,
}

#[derive(Debug, Args)]
pub struct ClearArgs {
    /// Confirm the clear. Without it, nothing is removed.
    #[arg(long)]
    yes: bool,
    /// Also remove pinned items.
    #[arg(long)]
    all: bool,
    #[command(flatten)]
    output: OutputArgs,
}

impl ClipboardCmd {
    /// Connect to the agent and run the subcommand.
    pub async fn run(self) -> Result<()> {
        let connection = agent::connect().await;
        execute(self, connection, &mut io::stdout()).await
    }
}

/// Run `cmd` over an already-made connection. Split out so tests can supply an
/// in-memory agent and capture output.
async fn execute(
    cmd: ClipboardCmd,
    connection: Result<AgentClient, ConnectError>,
    out: &mut impl Write,
) -> Result<()> {
    if let ClipboardCmd::Clear(ClearArgs { yes: false, .. }) = &cmd {
        bail!(
            "refusing to clear the clipboard history without --yes (add --all to remove pinned items too)"
        );
    }
    let client = connection.context(
        "clipboard requires a running, compatible OpenLogi agent; start the OpenLogi app or agent and try again (no direct store fallback)",
    )?;
    match cmd {
        ClipboardCmd::List(options) => list(&client, String::new(), options, out).await,
        ClipboardCmd::Search(args) => list(&client, args.query, args.options, out).await,
        ClipboardCmd::Copy(args) => copy(&client, args, out).await,
        ClipboardCmd::Pin(args) => set_pin(&client, args, true, out).await,
        ClipboardCmd::Unpin(args) => set_pin(&client, args, false, out).await,
        ClipboardCmd::Delete(args) => delete(&client, args, out).await,
        ClipboardCmd::Clear(args) => clear(&client, args, out).await,
        ClipboardCmd::Pause(args) => set_paused(&client, args, true, out).await,
        ClipboardCmd::Resume(args) => set_paused(&client, args, false, out).await,
        ClipboardCmd::Status(args) => status(&client, args, out).await,
        ClipboardCmd::ImportMaccy(args) => import_maccy(&client, args, out).await,
    }
}

/// Make one agent call, turning a missing answer into a readable error.
async fn rpc<T>(request: impl Future<Output = Result<T, RpcError>>, doing: &str) -> Result<T> {
    agent::call(request).await.map_err(|failure| match failure {
        CallFailure::TimedOut => anyhow!("the running Agent timed out while {doing}"),
        CallFailure::Disconnected => anyhow!("the running Agent disconnected while {doing}"),
    })
}

async fn list(
    client: &AgentClient,
    query: String,
    options: ListOptions,
    out: &mut impl Write,
) -> Result<()> {
    let page = rpc(
        client.clipboard_search(context::current(), query, None, 0, options.limit),
        "searching the clipboard history",
    )
    .await?;
    if let Some(error) = &page.regex_error {
        bail!("invalid search pattern: {error}");
    }
    if options.output.json {
        write_json(out, &page_json(&page, options.show_contents))?;
    } else {
        write_page(out, &page, options.show_contents)?;
    }
    Ok(())
}

async fn copy(client: &AgentClient, args: ItemArgs, out: &mut impl Write) -> Result<()> {
    rpc(
        client.clipboard_choose(context::current(), args.id, None),
        "copying the item",
    )
    .await?
    .map_err(anyhow::Error::from)?;
    if args.output.json {
        write_json(out, &json!({ "id": args.id, "copied": true }))?;
    } else {
        writeln!(out, "copied item {} to the clipboard", args.id)?;
    }
    Ok(())
}

async fn set_pin(
    client: &AgentClient,
    args: ItemArgs,
    pinned: bool,
    out: &mut impl Write,
) -> Result<()> {
    let key = rpc(
        client.clipboard_pin(context::current(), args.id, Some(pinned)),
        "changing the pin",
    )
    .await?
    .ok_or_else(|| anyhow!("clipboard item {} was not found", args.id))?;
    let key = key.map(|c| c.to_string());
    if args.output.json {
        write_json(
            out,
            &json!({ "id": args.id, "pinned": pinned, "pin_key": key }),
        )?;
    } else if let Some(key) = key.filter(|_| pinned) {
        writeln!(out, "pinned item {} as {key}", args.id)?;
    } else {
        writeln!(
            out,
            "{} item {}",
            if pinned { "pinned" } else { "unpinned" },
            args.id
        )?;
    }
    Ok(())
}

async fn delete(client: &AgentClient, args: ItemArgs, out: &mut impl Write) -> Result<()> {
    let existed = rpc(
        client.clipboard_delete(context::current(), args.id),
        "deleting the item",
    )
    .await?;
    if !existed {
        bail!("clipboard item {} was not found", args.id);
    }
    if args.output.json {
        write_json(out, &json!({ "id": args.id, "deleted": true }))?;
    } else {
        writeln!(out, "deleted item {}", args.id)?;
    }
    Ok(())
}

async fn clear(client: &AgentClient, args: ClearArgs, out: &mut impl Write) -> Result<()> {
    let (scope, label) = if args.all {
        (ClearScope::All, "all")
    } else {
        (ClearScope::UnpinnedOnly, "unpinned_only")
    };
    let removed = rpc(
        client.clipboard_clear(context::current(), scope),
        "clearing the history",
    )
    .await?;
    if args.output.json {
        write_json(out, &json!({ "removed": removed, "scope": label }))?;
    } else {
        writeln!(out, "removed {removed} item(s) ({label})")?;
    }
    Ok(())
}

async fn set_paused(
    client: &AgentClient,
    args: OutputArgs,
    paused: bool,
    out: &mut impl Write,
) -> Result<()> {
    rpc(
        client.clipboard_set_paused(context::current(), paused),
        "changing the recording state",
    )
    .await?;
    if args.json {
        write_json(out, &json!({ "paused": paused }))?;
    } else {
        writeln!(
            out,
            "clipboard recording {}",
            if paused { "paused" } else { "resumed" }
        )?;
    }
    Ok(())
}

async fn status(client: &AgentClient, args: OutputArgs, out: &mut impl Write) -> Result<()> {
    let status = rpc(
        client.clipboard_status(context::current()),
        "reading the clipboard status",
    )
    .await?;
    if args.json {
        write_json(out, &status)?;
    } else {
        write_status(out, &status)?;
    }
    Ok(())
}

async fn import_maccy(client: &AgentClient, args: ImportArgs, out: &mut impl Write) -> Result<()> {
    // macOS keeps Maccy's container from the agent until it has Full Disk
    // Access, while this terminal may read it: stage a copy the agent can open.
    let staged = stage_maccy_store(args.from.as_deref())?;
    let result = rpc(
        client.clipboard_import_maccy(
            context::current(),
            staged.as_ref().map(|dir| dir.path().to_path_buf()),
        ),
        "importing the Maccy history",
    )
    .await;
    drop(staged);
    let imported = result?.map_err(anyhow::Error::from)?;
    if args.output.json {
        write_json(out, &json!({ "imported": imported }))?;
    } else {
        writeln!(out, "imported {imported} item(s) from Maccy")?;
    }
    Ok(())
}

/// A private copy of Maccy's store under OpenLogi's data directory, removed
/// when dropped.
struct StagedStore(PathBuf);

impl StagedStore {
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for StagedStore {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Copy Maccy's store from `from` (default: Maccy's container) into a private
/// directory the agent can read. `None` when this process may not read it
/// either: the agent then tries Maccy's container itself.
fn stage_maccy_store(from: Option<&Path>) -> Result<Option<StagedStore>> {
    use openlogi_core::clipboard::maccy::{
        copy_maccy_store, default_maccy_container, find_maccy_sqlite,
    };
    let container = match from {
        Some(dir) => dir.to_path_buf(),
        None => default_maccy_container().context("no home directory to find Maccy in")?,
    };
    let Some(src_db) = find_maccy_sqlite(&container) else {
        if from.is_some() {
            bail!("no Maccy Storage.sqlite found in {}", container.display());
        }
        return Ok(None);
    };
    let dir = openlogi_core::paths::data_dir()
        .context("no data directory to stage the Maccy store in")?
        .join(format!("maccy-import-{}", std::process::id()));
    std::fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let staged = StagedStore(dir);
    match copy_maccy_store(&src_db, &staged.path().join("Storage.sqlite")) {
        Ok(()) => Ok(Some(staged)),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => Ok(None),
        Err(error) => Err(error).context("could not copy the Maccy store"),
    }
}

fn write_json(out: &mut impl Write, value: &impl Serialize) -> Result<()> {
    serde_json::to_writer_pretty(&mut *out, value)?;
    writeln!(out)?;
    Ok(())
}

/// Lower-case kind name such as `text` or `image`.
fn kind_label(item: &ClipSummary) -> String {
    format!("{:?}", item.kind).to_lowercase()
}

fn pin_label(item: &ClipSummary) -> String {
    item.pin_key
        .map_or_else(|| "-".to_owned(), |c| c.to_string())
}

fn source_label(item: &ClipSummary) -> &str {
    item.source_app_name
        .as_deref()
        .or(item.source_app_id.as_deref())
        .unwrap_or("-")
}

/// One item as JSON. `preview` and `custom_title` are `null` unless
/// `show_contents` is set; every other field is metadata.
fn item_json(item: &ClipSummary, show_contents: bool) -> Value {
    json!({
        "id": item.id,
        "kind": kind_label(item),
        "source_app_id": item.source_app_id,
        "source_app_name": item.source_app_name,
        "first_copied_ms": item.first_copied_ms,
        "last_copied_ms": item.last_copied_ms,
        "copy_count": item.copy_count,
        "byte_size": item.byte_size,
        "pinned": item.pin_key.is_some(),
        "pin_key": item.pin_key.map(|c| c.to_string()),
        "preview": show_contents.then_some(item.preview.as_str()),
        "custom_title": show_contents.then_some(item.custom_title.as_deref()).flatten(),
    })
}

fn page_json(page: &ClipboardPage, show_contents: bool) -> Value {
    json!({
        "total_matches": page.total_matches,
        "items": page
            .items
            .iter()
            .map(|item| item_json(item, show_contents))
            .collect::<Vec<_>>(),
    })
}

fn write_page(out: &mut impl Write, page: &ClipboardPage, show_contents: bool) -> Result<()> {
    if page.items.is_empty() {
        writeln!(out, "No clipboard items.")?;
    }
    for item in &page.items {
        writeln!(
            out,
            "{:>8}  {:<10}  {:<24}  first {}  last {}  copies {}  {} bytes  pin {}",
            item.id,
            kind_label(item),
            source_label(item),
            item.first_copied_ms,
            item.last_copied_ms,
            item.copy_count,
            item.byte_size,
            pin_label(item),
        )?;
        if show_contents {
            writeln!(out, "          preview: {}", item.preview)?;
            if let Some(title) = &item.custom_title {
                writeln!(out, "          title: {title}")?;
            }
        }
    }
    writeln!(
        out,
        "{} of {} matching item(s) shown.",
        page.items.len(),
        page.total_matches
    )?;
    Ok(())
}

fn write_status(out: &mut impl Write, status: &ClipboardRuntimeStatus) -> Result<()> {
    writeln!(out, "supported: {}", yes_no(status.supported))?;
    writeln!(out, "enabled: {}", yes_no(status.enabled))?;
    writeln!(out, "paused: {}", yes_no(status.paused))?;
    writeln!(out, "permission: {:?}", status.permission)?;
    writeln!(out, "storage: {:?}", status.storage)?;
    writeln!(
        out,
        "items: {} ({} pinned), {} bytes of payload, {} bytes on disk",
        status.stats.total_items,
        status.stats.pinned_items,
        status.stats.total_bytes,
        status.disk_bytes,
    )?;
    if let Some(error) = &status.hotkey_error {
        writeln!(out, "hotkey error: {error}")?;
    }
    Ok(())
}

fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}
