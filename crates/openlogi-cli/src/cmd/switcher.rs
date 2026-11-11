//! `openlogi switcher` — open and close the app switcher canvas from the
//! command line, without a mouse button.
//!
//! `open` shows the same click-mode canvas a button press would, pinned on
//! the requested page with the live windows. It needs a running, compatible
//! agent: the canvas is drawn by the overlay the agent drives.

use anyhow::{Context, Result, anyhow};
use clap::{Args, Subcommand};
use openlogi_ipc::AgentClient;
use openlogi_ipc::client::ConnectError;
use tarpc::context;

use crate::agent::{self, CallFailure};

#[derive(Debug, Args)]
pub struct SwitcherArgs {
    /// What to do with the switcher canvas.
    #[command(subcommand)]
    pub action: SwitcherAction,
}

#[derive(Debug, Subcommand)]
pub enum SwitcherAction {
    /// Show the switcher canvas on a page and keep it open. Opening while it
    /// is already open moves it to the requested page.
    Open {
        /// Page to show, counting from 0. A page that does not exist shows the first.
        #[arg(long, value_name = "N", default_value_t = 0)]
        page: u32,
    },
    /// Close the switcher canvas without choosing a tile.
    Close,
}

/// Run one `switcher` action against the running agent.
pub async fn run(args: SwitcherArgs) -> Result<()> {
    let client = agent::connect().await;
    execute(args, client).await
}

/// The action against `connection`. Kept apart from [`run`] so the failure
/// wording can be tested without a live agent.
async fn execute(args: SwitcherArgs, connection: Result<AgentClient, ConnectError>) -> Result<()> {
    let client = connection.context(
        "switcher requires a running, compatible OpenLogi agent; start the matching OpenLogi build with the same OPENLOGI_PROFILE",
    )?;
    match args.action {
        SwitcherAction::Open { page } => {
            agent::call(client.switcher_preview(context::current(), page))
                .await
                .map_err(|failure| failure_message("open the switcher", failure))?;
        }
        SwitcherAction::Close => {
            agent::call(client.switcher_close(context::current()))
                .await
                .map_err(|failure| failure_message("close the switcher", failure))?;
        }
    }
    Ok(())
}

/// Words a call that produced no answer.
fn failure_message(what: &str, failure: CallFailure) -> anyhow::Error {
    match failure {
        CallFailure::TimedOut => anyhow!("the running Agent timed out trying to {what}"),
        CallFailure::Disconnected => {
            anyhow!("the running Agent disconnected trying to {what}")
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::{SwitcherAction, SwitcherArgs};

    #[derive(Debug, Parser)]
    struct Cli {
        #[command(subcommand)]
        cmd: Command,
    }

    #[derive(Debug, clap::Subcommand)]
    enum Command {
        Switcher(SwitcherArgs),
    }

    fn parse(args: &[&str]) -> SwitcherAction {
        let mut argv = vec!["openlogi", "switcher"];
        argv.extend_from_slice(args);
        match Cli::try_parse_from(argv).expect("valid arguments").cmd {
            Command::Switcher(args) => args.action,
        }
    }

    #[test]
    fn open_defaults_to_the_first_page() {
        assert!(matches!(
            parse(&["open"]),
            SwitcherAction::Open { page: 0 }
        ));
    }

    #[test]
    fn open_takes_a_page_number() {
        assert!(matches!(
            parse(&["open", "--page", "3"]),
            SwitcherAction::Open { page: 3 }
        ));
    }

    #[test]
    fn close_takes_no_arguments() {
        assert!(matches!(parse(&["close"]), SwitcherAction::Close));
        let rejected = Cli::try_parse_from(["openlogi", "switcher", "close", "--page", "1"]);
        assert!(rejected.is_err(), "close has no page");
    }

    #[test]
    fn a_negative_page_is_refused() {
        let rejected = Cli::try_parse_from(["openlogi", "switcher", "open", "--page", "-1"]);
        assert!(rejected.is_err());
    }
}
