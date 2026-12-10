//! Background monitoring: save a snapshot every `CHECK_INTERVAL_MINUTES`.

use std::sync::Arc;

use tokio::sync::watch;
use tokio::time::MissedTickBehavior;
use tracing::{info, warn};

use crate::state::AppState;

pub async fn run(state: Arc<AppState>, mut shutdown: watch::Receiver<bool>) {
    let mut ticker = tokio::time::interval(state.config.interval);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

    // The first tick fires immediately; `main` already saved the initial
    // snapshot, so consume it instead of writing a duplicate row.
    ticker.tick().await;

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                match state.collect_and_save().await {
                    Ok(snapshot) => info!(
                        online = snapshot.online,
                        players = snapshot.players.len(),
                        "snapshot saved"
                    ),
                    Err(error) => warn!("snapshot failed: {error:#}"),
                }
            }
            result = shutdown.changed() => {
                if result.is_err() || *shutdown.borrow() {
                    break;
                }
            }
        }
    }

    info!("background monitor stopped");
}
