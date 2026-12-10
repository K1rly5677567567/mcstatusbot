//! Shared application state.

use anyhow::{Context, Result};
use tokio::sync::Mutex;

use crate::config::Config;
use crate::history::{self, Snapshot};
use crate::minecraft;

pub struct AppState {
    pub config: Config,
    history_lock: Mutex<()>,
}

impl AppState {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            history_lock: Mutex::new(()),
        }
    }

    /// Query the server and append a row to the spreadsheet.
    ///
    /// The lock serializes the background monitor and the admin `/save`
    /// command so two snapshots can never interleave.
    pub async fn collect_and_save(&self) -> Result<Snapshot> {
        let _guard = self.history_lock.lock().await;

        let status =
            minecraft::status(&self.config.server_address, self.config.status_timeout).await?;
        let snapshot = Snapshot::new(status.online, status.players);

        let path = self.config.excel_file.clone();
        let row = snapshot.clone();
        tokio::task::spawn_blocking(move || history::append(&path, &row))
            .await
            .context("spreadsheet writer task panicked")??;

        Ok(snapshot)
    }
}
