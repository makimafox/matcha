use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::PathBuf,
};

use serde::{Deserialize, Serialize};

const MAX_HISTORY: usize = 100;
const MIN_LOG_SIZE_BYTES: usize = 1024;

#[derive(Clone, Deserialize, Serialize)]
pub struct Event {
    pub timestamp: u64,
    #[serde(default = "default_category")]
    pub category: String,
    pub message: String,
}

fn default_category() -> String {
    "System".to_string()
}

fn log_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".matcha/events.jsonl"))
}

pub fn format_timestamp(timestamp: u64) -> String {
    let local = timestamp.saturating_add(7 * 3600);
    let days = (local / 86400) as i64;
    let seconds = local % 86400;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_part = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_part + 2) / 5 + 1;
    let month = month_part + if month_part < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        seconds / 3600,
        (seconds % 3600) / 60,
        seconds % 60
    )
}

pub fn category(message: &str) -> &'static str {
    let message = message.to_ascii_lowercase();
    if message.contains("thermal") || message.contains("cooldown") {
        "Thermal"
    } else if message.contains("trigger")
        || message.contains("process ")
        || message.contains("interface ")
    {
        "Trigger"
    } else if message.contains("session") {
        "Session"
    } else if message.contains("battery") || message.contains("ac power") {
        "Battery"
    } else if message.contains("display") {
        "Display"
    } else if message.contains("clamshell")
        || message.contains("sleepdisabled")
        || message.contains("reset")
    {
        "Power"
    } else if message.contains("terms") {
        "App"
    } else {
        "System"
    }
}

pub fn load(max_size_bytes: usize) -> Vec<Event> {
    let Some(path) = log_path() else {
        return Vec::new();
    };
    trim_file(&path, max_size_bytes);
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };

    let mut events: Vec<Event> = BufReader::new(file)
        .lines()
        .filter_map(Result::ok)
        .filter_map(|line| serde_json::from_str(&line).ok())
        .collect();
    let start = events.len().saturating_sub(MAX_HISTORY);
    events.drain(..start);
    events.reverse();
    events
}

pub fn append(timestamp: u64, category: &str, message: &str, max_size_bytes: usize) {
    let Some(path) = log_path() else {
        return;
    };
    let Some(directory) = path.parent() else {
        return;
    };
    if fs::create_dir_all(directory).is_err() {
        return;
    }

    if let Ok(line) = serde_json::to_string(&Event {
        timestamp,
        category: category.to_string(),
        message: message.to_string(),
    }) {
        let mut line = line.into_bytes();
        line.push(b'\n');
        let max_size_bytes = max_size_bytes.max(MIN_LOG_SIZE_BYTES);
        if fs::metadata(&path)
            .map(|metadata| metadata.len() as usize + line.len() > max_size_bytes)
            .unwrap_or(false)
        {
            trim_file_for_append(&path, max_size_bytes.saturating_sub(line.len()));
        }
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = file.write_all(&line);
        }
    }
}

fn trim_file(path: &std::path::Path, max_size_bytes: usize) {
    let max_size_bytes = max_size_bytes.max(MIN_LOG_SIZE_BYTES);
    if fs::metadata(path)
        .map(|metadata| metadata.len() as usize > max_size_bytes)
        .unwrap_or(false)
    {
        trim_file_for_append(path, max_size_bytes);
    }
}

fn trim_file_for_append(path: &std::path::Path, keep_bytes: usize) {
    let Ok(contents) = fs::read(path) else {
        return;
    };
    let start = contents.len().saturating_sub(keep_bytes);
    let start = if start == 0 {
        0
    } else {
        contents[start..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map(|offset| start + offset + 1)
            .unwrap_or(contents.len())
    };
    let _ = fs::write(path, &contents[start..]);
}
