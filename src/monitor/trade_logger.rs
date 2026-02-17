use std::io::Write;
use std::fs::OpenOptions;
use std::path::Path;

use anyhow::Result;
use tracing::error;

use super::types::TradeRecord;

/// Append-only JSONL trade logger.
pub struct TradeLogger {
    path: String,
}

impl TradeLogger {
    pub fn new(path: &str) -> Self {
        Self {
            path: path.to_string(),
        }
    }

    /// Log a trade record to the JSONL file.
    pub fn log(&self, record: &TradeRecord) -> Result<()> {
        let json = serde_json::to_string(record)?;

        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;

        writeln!(file, "{}", json)?;
        Ok(())
    }

    /// Read all trade records from the log file.
    pub fn read_all(&self) -> Result<Vec<TradeRecord>> {
        if !Path::new(&self.path).exists() {
            return Ok(Vec::new());
        }

        let content = std::fs::read_to_string(&self.path)?;
        let records: Vec<TradeRecord> = content
            .lines()
            .filter(|l| !l.is_empty())
            .filter_map(|l| {
                serde_json::from_str(l)
                    .map_err(|e| error!(error = %e, line = l, "Failed to parse trade record"))
                    .ok()
            })
            .collect();

        Ok(records)
    }
}
