//! Telegram command handlers.

use std::sync::Arc;

use teloxide::prelude::*;
use teloxide::types::InputFile;
use teloxide::utils::command::BotCommands;

use crate::minecraft::{stats_message, status};
use crate::state::AppState;

#[derive(BotCommands, Clone)]
#[command(rename_rule = "lowercase")]
pub enum Command {
    /// Start working and show the command list
    Start,
    /// Show the current server status
    Stats,
    /// Show information about the bot
    Info,
    /// Save the current online state to the spreadsheet (admins only)
    Save,
    /// Send the spreadsheet with online history (admins only)
    #[command(rename = "activity_get")]
    ActivityGet,
    /// Check whether you are an admin
    AdminCheck,
}

const START_TEXT: &str = "\
Hello! I am a Minecraft server status monitoring bot.
Available commands:
/stats - current server status
/info - bot information
/admin_check - check admin status
/save - save current status to the spreadsheet (admins only)
/activity_get - get the online history file (admins only)";

const INFO_TEXT: &str = "\
🤖 Minecraft server monitoring bot

Features:
• Check current online players
• Real-time player monitoring
• Automatic statistics saving to Excel
• Report sending to administrators

Commands:
/start - start working
/stats - server status
/info - bot information";

const NO_PERMISSION: &str = "❌ You don't have permission to use this command.";

pub async fn handle_command(
    bot: Bot,
    msg: Message,
    cmd: Command,
    state: Arc<AppState>,
) -> ResponseResult<()> {
    let chat_id = msg.chat.id;

    match cmd {
        Command::Start => {
            bot.send_message(chat_id, START_TEXT).await?;
        }
        Command::Stats => {
            bot.send_message(chat_id, "🧐 Getting server status...")
                .await?;

            let text = match status(&state.config.server_address, state.config.status_timeout).await
            {
                Ok(status) => stats_message(&status),
                Err(error) => format!("Error getting server status: {error:#}"),
            };
            bot.send_message(chat_id, text).await?;
        }
        Command::Info => {
            bot.send_message(chat_id, INFO_TEXT).await?;
        }
        Command::Save => {
            if !is_admin(&state, &msg) {
                bot.send_message(chat_id, NO_PERMISSION).await?;
                return Ok(());
            }

            bot.send_message(chat_id, "💾 Saving current online status...")
                .await?;

            match state.collect_and_save().await {
                Ok(snapshot) => {
                    let text = format!(
                        "✅ Saved: {} player(s) online ({} {}).",
                        snapshot.online, snapshot.date, snapshot.time
                    );
                    bot.send_message(chat_id, text).await?;
                }
                Err(error) => {
                    bot.send_message(chat_id, format!("❌ Error saving: {error:#}"))
                        .await?;
                }
            }
        }
        Command::ActivityGet => {
            if !is_admin(&state, &msg) {
                bot.send_message(chat_id, NO_PERMISSION).await?;
                return Ok(());
            }

            let path = &state.config.excel_file;
            if !path.exists() {
                let text = format!("❌ File '{}' not found.", path.display());
                bot.send_message(chat_id, text).await?;
                return Ok(());
            }

            match bot
                .send_document(chat_id, InputFile::file(path))
                .caption("📊 Online players history file")
                .await
            {
                Ok(_) => {
                    bot.send_message(chat_id, "✅ File sent successfully.")
                        .await?;
                }
                Err(error) => {
                    bot.send_message(chat_id, format!("❌ Error sending file: {error}"))
                        .await?;
                }
            }
        }
        Command::AdminCheck => {
            let text = if is_admin(&state, &msg) {
                "✅ You are an administrator.\nAvailable commands:\n/activity_get - get the statistics file"
            } else {
                "❌ You are not an administrator."
            };
            bot.send_message(chat_id, text).await?;
        }
    }

    Ok(())
}

fn is_admin(state: &AppState, msg: &Message) -> bool {
    msg.from
        .as_ref()
        .is_some_and(|user| state.config.admin_ids.contains(&user.id.0))
}
