//! Online history storage: append one row per snapshot to an `.xlsx` file.
//!
//! The schema matches the Python version: `Date`, `Time`, `Day of week`,
//! `Total online` and `Player 1` .. `Player 50`. The file is written atomically
//! (temp file + rename) so a crash never leaves a corrupt spreadsheet.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use calamine::{Data, Reader, open_workbook_auto};
use chrono::{Datelike, Local, Weekday};
use rust_xlsxwriter::Workbook;

pub const PLAYER_COLUMNS: usize = 50;
pub const COLUMNS: usize = 4 + PLAYER_COLUMNS;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub date: String,
    pub time: String,
    pub weekday: &'static str,
    pub online: u64,
    pub players: Vec<String>,
}

impl Snapshot {
    pub fn new(online: u64, players: Vec<String>) -> Self {
        let now = Local::now();

        Self {
            date: now.format("%Y-%m-%d").to_string(),
            time: now.format("%H:%M:%S").to_string(),
            weekday: weekday_name(now.weekday()),
            online,
            players: players.into_iter().take(PLAYER_COLUMNS).collect(),
        }
    }
}

fn weekday_name(weekday: Weekday) -> &'static str {
    match weekday {
        Weekday::Mon => "Mon",
        Weekday::Tue => "Tue",
        Weekday::Wed => "Wed",
        Weekday::Thu => "Thu",
        Weekday::Fri => "Fri",
        Weekday::Sat => "Sat",
        Weekday::Sun => "Sun",
    }
}

pub fn append(path: &Path, snapshot: &Snapshot) -> Result<()> {
    let mut rows = read_rows(path)?;
    if rows.is_empty() {
        rows.push(header_row());
    }
    rows.push(snapshot_row(snapshot));

    write_rows(path, &rows)
        .with_context(|| format!("failed to write spreadsheet `{}`", path.display()))
}

fn header_row() -> Vec<String> {
    let mut row = vec![
        "Date".to_string(),
        "Time".to_string(),
        "Day of week".to_string(),
        "Total online".to_string(),
    ];
    row.extend((1..=PLAYER_COLUMNS).map(|index| format!("Player {index}")));
    row
}

fn snapshot_row(snapshot: &Snapshot) -> Vec<String> {
    let mut row = vec![
        snapshot.date.clone(),
        snapshot.time.clone(),
        snapshot.weekday.to_string(),
        snapshot.online.to_string(),
    ];
    row.extend(snapshot.players.iter().cloned());
    row.resize(COLUMNS, String::new());
    row
}

fn read_rows(path: &Path) -> Result<Vec<Vec<String>>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    if fs::metadata(path)?.len() == 0 {
        return Ok(Vec::new());
    }

    let mut workbook = open_workbook_auto(path)
        .with_context(|| format!("failed to open spreadsheet `{}`", path.display()))?;

    let range = match workbook.worksheet_range("Sheet1") {
        Ok(range) => range,
        Err(_) => workbook
            .worksheet_range_at(0)
            .transpose()
            .with_context(|| format!("failed to read spreadsheet `{}`", path.display()))?
            .context("spreadsheet has no worksheets")?,
    };

    Ok(range
        .rows()
        .map(|row| row.iter().map(cell_to_string).collect())
        .collect())
}

fn cell_to_string(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::Float(value) if value.fract() == 0.0 => format!("{value:.0}"),
        other => other.to_string(),
    }
}

fn write_rows(path: &Path, rows: &[Vec<String>]) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let mut workbook = Workbook::new();
    {
        let sheet = workbook.add_worksheet();
        for (row_index, row) in rows.iter().enumerate() {
            for (column_index, value) in row.iter().enumerate() {
                let row = row_index as u32;
                let column = column_index as u16;

                // Keep the online count numeric, like pandas did.
                if column_index == 3
                    && row_index > 0
                    && let Ok(number) = value.parse::<f64>()
                {
                    sheet.write_number(row, column, number)?;
                    continue;
                }
                sheet.write_string(row, column, value)?;
            }
        }
    }

    let temporary = temporary_path(path);
    if let Err(error) = workbook.save(&temporary) {
        let _ = fs::remove_file(&temporary);
        return Err(error).context("failed to save workbook");
    }
    replace_file(&temporary, path).with_context(|| {
        format!(
            "failed to move `{}` into place `{}`",
            temporary.display(),
            path.display()
        )
    })?;

    Ok(())
}

fn temporary_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("players_online.xlsx");
    path.with_file_name(format!(".{name}.tmp"))
}

#[cfg(not(windows))]
fn replace_file(temporary: &Path, path: &Path) -> std::io::Result<()> {
    fs::rename(temporary, path)
}

#[cfg(windows)]
fn replace_file(temporary: &Path, path: &Path) -> std::io::Result<()> {
    if path.exists() {
        fs::remove_file(path)?;
    }
    fs::rename(temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(date: &str, time: &str, online: u64, players: &[&str]) -> Snapshot {
        Snapshot {
            date: date.to_string(),
            time: time.to_string(),
            weekday: "Wed",
            online,
            players: players.iter().map(|name| (*name).to_string()).collect(),
        }
    }

    #[test]
    fn writes_header_and_appends_rows() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("players_online.xlsx");

        append(
            &path,
            &snapshot("2026-12-10", "12:00:00", 2, &["Notch", "Herobrine"]),
        )
        .unwrap();
        append(&path, &snapshot("2026-12-10", "12:15:00", 0, &[])).unwrap();

        let rows = read_rows(&path).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].len(), COLUMNS);
        assert_eq!(rows[0][0], "Date");
        assert_eq!(rows[0][3], "Total online");
        assert_eq!(rows[0][4], "Player 1");
        assert_eq!(rows[0][53], "Player 50");

        assert_eq!(rows[1][0], "2026-12-10");
        assert_eq!(rows[1][1], "12:00:00");
        assert_eq!(rows[1][2], "Wed");
        assert_eq!(rows[1][3], "2");
        assert_eq!(rows[1][4], "Notch");
        assert_eq!(rows[1][5], "Herobrine");
        assert_eq!(rows[1][6], "");

        assert_eq!(rows[2][3], "0");
        assert_eq!(rows[2][4], "");
    }

    #[test]
    fn creates_missing_directories() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("nested/dir/history.xlsx");

        append(&path, &snapshot("2026-12-10", "12:00:00", 1, &["Steve"])).unwrap();

        assert!(path.exists());
        assert_eq!(read_rows(&path).unwrap().len(), 2);
    }

    #[test]
    fn truncates_players_to_fifty_columns() {
        let players: Vec<String> = (0..60).map(|index| format!("Player{index}")).collect();
        let snapshot = Snapshot::new(60, players);
        assert_eq!(snapshot.players.len(), PLAYER_COLUMNS);
    }

    #[test]
    fn treats_empty_file_as_new_history() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("empty.xlsx");
        fs::write(&path, []).unwrap();

        append(&path, &snapshot("2026-12-10", "12:00:00", 1, &[])).unwrap();
        assert_eq!(read_rows(&path).unwrap().len(), 2);
    }

    #[test]
    fn header_matches_python_schema() {
        let row = header_row();
        assert_eq!(row.len(), COLUMNS);
        assert_eq!(&row[..4], ["Date", "Time", "Day of week", "Total online"]);
        assert_eq!(row[4], "Player 1");
        assert_eq!(row[53], "Player 50");
    }
}
