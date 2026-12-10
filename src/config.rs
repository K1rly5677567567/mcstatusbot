//! Bot configuration, loaded from environment variables (or a `.env` file).

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail};

#[derive(Debug, Clone)]
pub struct Config {
    pub token: String,
    pub server_address: String,
    pub admin_ids: HashSet<u64>,
    pub excel_file: PathBuf,
    pub interval: Duration,
    pub status_timeout: Duration,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let token = get("TELOXIDE_TOKEN")
            .or_else(|| get("BOT_TOKEN"))
            .or_else(|| get("TOKEN"))
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .context("TELOXIDE_TOKEN is not set (get a token from @BotFather)")?;

        let server_address = get("SERVER_ADDRESS")
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .context("SERVER_ADDRESS is not set, e.g. SERVER_ADDRESS=play.example.com:25565")?;

        let admin_ids = parse_admin_ids(get("ADMIN_IDS").as_deref().unwrap_or_default())?;

        let excel_file = get("EXCEL_FILE")
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("players_online.xlsx"));

        let interval_minutes = parse_positive(
            get("CHECK_INTERVAL_MINUTES").as_deref(),
            15,
            "CHECK_INTERVAL_MINUTES",
        )?;
        let timeout_seconds = parse_positive(
            get("STATUS_TIMEOUT_SECONDS").as_deref(),
            5,
            "STATUS_TIMEOUT_SECONDS",
        )?;

        Ok(Self {
            token,
            server_address,
            admin_ids,
            excel_file,
            interval: Duration::from_secs(interval_minutes * 60),
            status_timeout: Duration::from_secs(timeout_seconds),
        })
    }
}

pub fn parse_admin_ids(raw: &str) -> Result<HashSet<u64>> {
    let mut ids = HashSet::new();

    for token in raw
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|token| !token.is_empty())
    {
        let id = token
            .parse::<u64>()
            .with_context(|| format!("invalid Telegram user id `{token}` in ADMIN_IDS"))?;
        ids.insert(id);
    }

    Ok(ids)
}

fn parse_positive(raw: Option<&str>, default: u64, name: &str) -> Result<u64> {
    let Some(raw) = raw else {
        return Ok(default);
    };
    let value = raw
        .trim()
        .parse::<u64>()
        .with_context(|| format!("{name} must be a positive integer, got `{raw}`"))?;
    if value == 0 {
        bail!("{name} must be at least 1");
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_from(pairs: &[(&str, &str)]) -> Result<Config> {
        Config::from_lookup(|key| {
            pairs
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_string())
        })
    }

    #[test]
    fn loads_required_and_defaults() {
        let config = config_from(&[
            ("TELOXIDE_TOKEN", "123:abc"),
            ("SERVER_ADDRESS", "play.example.com"),
        ])
        .unwrap();

        assert_eq!(config.token, "123:abc");
        assert_eq!(config.server_address, "play.example.com");
        assert_eq!(config.excel_file, PathBuf::from("players_online.xlsx"));
        assert_eq!(config.interval, Duration::from_secs(15 * 60));
        assert_eq!(config.status_timeout, Duration::from_secs(5));
        assert!(config.admin_ids.is_empty());
    }

    #[test]
    fn parses_admin_ids_with_mixed_separators() {
        let ids = parse_admin_ids("123, 456 789,\n101112").unwrap();
        assert_eq!(ids.len(), 4);
        assert!(ids.contains(&456));
    }

    #[test]
    fn rejects_invalid_admin_id() {
        assert!(parse_admin_ids("123,@nickname").is_err());
    }

    #[test]
    fn requires_token_and_server() {
        assert!(config_from(&[]).is_err());
        assert!(config_from(&[("TELOXIDE_TOKEN", "x")]).is_err());
    }

    #[test]
    fn rejects_zero_interval() {
        let result = config_from(&[
            ("TELOXIDE_TOKEN", "x"),
            ("SERVER_ADDRESS", "localhost"),
            ("CHECK_INTERVAL_MINUTES", "0"),
        ]);
        assert!(result.is_err());
    }

    #[test]
    fn accepts_legacy_token_variable() {
        let config = config_from(&[("TOKEN", "legacy"), ("SERVER_ADDRESS", "localhost")]).unwrap();
        assert_eq!(config.token, "legacy");
    }
}
