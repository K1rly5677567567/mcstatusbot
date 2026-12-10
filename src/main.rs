//! MC status bot — a Telegram bot that reports Minecraft server status and
//! keeps an Excel history of online players.

mod bot;
mod config;
mod history;
mod minecraft;
mod monitor;
mod state;

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use teloxide::types::UpdateKind;
use teloxide::{dptree, prelude::*};
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

use crate::bot::{Command, handle_command};
use crate::config::Config;
use crate::state::AppState;

const HELP: &str = "\
mcstatusbot — Telegram bot for Minecraft server status and Excel history

USAGE:
    mcstatusbot            Run the bot (reads config from the environment)
    mcstatusbot --check    Query the server once and print its status
    mcstatusbot --help     Show this help
    mcstatusbot --version  Show the version

ENVIRONMENT:
    TELOXIDE_TOKEN         Telegram bot token from @BotFather
    SERVER_ADDRESS         Minecraft server, e.g. play.example.com:25565
    ADMIN_IDS              Comma-separated Telegram user ids for admin commands
    EXCEL_FILE             History file (default: players_online.xlsx)
    CHECK_INTERVAL_MINUTES Snapshot interval (default: 15)
    STATUS_TIMEOUT_SECONDS Query timeout (default: 5)
";

#[tokio::main]
async fn main() -> Result<()> {
    dotenvy::dotenv().ok();
    init_tracing();

    match std::env::args().nth(1).as_deref() {
        Some("--check") => return check().await,
        Some("-h" | "--help") => {
            print!("{HELP}");
            return Ok(());
        }
        Some("-V" | "--version") => {
            println!("mcstatusbot {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Some(other) => bail!("unknown argument `{other}`; try --help"),
        None => {}
    }

    let config = Config::from_env()?;
    run_bot(config).await
}

async fn check() -> Result<()> {
    let address = std::env::var("SERVER_ADDRESS")
        .context("SERVER_ADDRESS is not set")?
        .trim()
        .to_string();
    let timeout = std::env::var("STATUS_TIMEOUT_SECONDS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(5);

    let status = minecraft::status(&address, Duration::from_secs(timeout)).await?;
    println!("{}", minecraft::stats_message(&status));
    Ok(())
}

async fn run_bot(config: Config) -> Result<()> {
    let state = Arc::new(AppState::new(config));

    if state.config.admin_ids.is_empty() {
        warn!("ADMIN_IDS is empty: /save and /activity_get are unavailable to everyone");
    }
    info!(
        server = %state.config.server_address,
        spreadsheet = %state.config.excel_file.display(),
        interval_minutes = state.config.interval.as_secs() / 60,
        "starting MC status bot"
    );

    let bot = Bot::new(&state.config.token);
    let me = bot
        .get_me()
        .await
        .context("Telegram rejected the bot token (getMe failed)")?;
    info!(username = %me.username(), "Telegram bot authorized");

    match state.collect_and_save().await {
        Ok(snapshot) => info!(online = snapshot.online, "initial snapshot saved"),
        Err(error) => warn!("initial snapshot failed: {error:#}"),
    }

    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    tokio::spawn(monitor::run(state.clone(), shutdown_rx));

    let handler = Update::filter_message()
        .filter_command::<Command>()
        .endpoint(handle_command);

    let default_bot = bot.clone();
    let mut dispatcher = Dispatcher::builder(bot, handler)
        .dependencies(dptree::deps![state.clone()])
        .default_handler(move |update: Arc<Update>| {
            let bot = default_bot.clone();
            async move {
                if let UpdateKind::Message(message) = &update.kind
                    && message.text().is_some_and(|text| text.starts_with('/'))
                {
                    let _ = bot
                        .send_message(message.chat.id, "❓ Unknown command. Try /start.")
                        .await;
                }
            }
        })
        .build();

    info!("bot is running; press Ctrl+C to stop");
    tokio::select! {
        _ = dispatcher.dispatch() => {}
        _ = shutdown_signal() => {
            info!("shutdown signal received");
        }
    }

    let _ = shutdown_tx.send(true);
    Ok(())
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("mcstatusbot=info,teloxide=warn"));

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};

        let mut terminate =
            signal(SignalKind::terminate()).expect("failed to install SIGTERM handler");
        tokio::select! {
            _ = ctrl_c => {}
            _ = terminate.recv() => {}
        }
    }

    #[cfg(not(unix))]
    ctrl_c.await;
}
