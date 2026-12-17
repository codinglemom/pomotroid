use std::path::Path;

use rusqlite::Connection;
use serde::Serialize;

use super::{queries::unix_now, wallet};

#[derive(Debug, Serialize)]
pub struct ExportSummary {
    pub sessions_count: usize,
    pub ledger_count: usize,
}

#[derive(Debug, Serialize)]
struct ExportSession {
    id: i64,
    started_at: i64,
    ended_at: Option<i64>,
    round_type: String,
    duration_secs: u32,
    completed: bool,
    reward_rate_minor_per_hour: Option<i64>,
}

#[derive(Debug, Serialize)]
struct ExportPayload {
    schema_version: u32,
    app_version: &'static str,
    exported_at: i64,
    wallet_summary: wallet::WalletSummary,
    sessions: Vec<ExportSession>,
    reward_ledger: Vec<wallet::LedgerEntry>,
}

/// Export all focus sessions and reward ledger rows as a readable JSON snapshot.
pub fn export_json(conn: &Connection, dest: &Path) -> Result<ExportSummary, String> {
    let wallet_summary = wallet::summary(conn)?;

    let sessions: Vec<ExportSession> = {
        let mut stmt = conn
            .prepare(
                "SELECT id, started_at, ended_at, round_type, duration_secs, completed, reward_rate_minor_per_hour
                 FROM sessions
                 ORDER BY started_at ASC, id ASC",
            )
            .map_err(|e| format!("export_database: {e}"))?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ExportSession {
                    id: r.get(0)?,
                    started_at: r.get(1)?,
                    ended_at: r.get(2)?,
                    round_type: r.get(3)?,
                    duration_secs: r.get(4)?,
                    completed: r.get::<_, i64>(5)? != 0,
                    reward_rate_minor_per_hour: r.get(6)?,
                })
            })
            .map_err(|e| format!("export_database: {e}"))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| format!("export_database: {e}"))?
    };

    let reward_ledger: Vec<wallet::LedgerEntry> = {
        let mut stmt = conn
            .prepare(
                "SELECT id, source_session_id, kind, amount_minor, created_at, note,
                        duration_secs, rate_minor_per_hour, started_at
                 FROM reward_ledger
                 ORDER BY id ASC",
            )
            .map_err(|e| format!("export_database: {e}"))?;
        let rows = stmt
            .query_map([], |r| {
                Ok(wallet::LedgerEntry {
                    id: r.get(0)?,
                    source_session_id: r.get(1)?,
                    kind: r.get(2)?,
                    amount_minor: r.get(3)?,
                    created_at: r.get(4)?,
                    note: r.get(5)?,
                    duration_secs: r.get(6)?,
                    rate_minor_per_hour: r.get(7)?,
                    started_at: r.get(8)?,
                })
            })
            .map_err(|e| format!("export_database: {e}"))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| format!("export_database: {e}"))?
    };

    let summary = ExportSummary {
        sessions_count: sessions.len(),
        ledger_count: reward_ledger.len(),
    };

    let payload = ExportPayload {
        schema_version: 1,
        app_version: env!("CARGO_PKG_VERSION"),
        exported_at: unix_now(),
        wallet_summary,
        sessions,
        reward_ledger,
    };

    let json = serde_json::to_string_pretty(&payload)
        .map_err(|e| format!("export_serialize: {e}"))?;
    std::fs::write(dest, json).map_err(|e| format!("export_write: {e}"))?;
    Ok(summary)
}

/// Create a transactionally consistent SQLite backup using `VACUUM INTO`.
pub fn backup_database(conn: &Connection, active_db_path: &Path, dest: &Path) -> Result<(), String> {
    if dest.as_os_str().is_empty() {
        return Err("backup_invalid_path".into());
    }
    if let (Ok(src_canon), Ok(dst_canon)) = (active_db_path.canonicalize(), dest.canonicalize()) {
        if src_canon == dst_canon {
            return Err("backup_same_as_active_db".into());
        }
    }
    if dest.exists() {
        std::fs::remove_file(dest).map_err(|e| format!("backup_overwrite: {e}"))?;
    }
    let dest_str = dest
        .to_str()
        .ok_or_else(|| "backup_invalid_path".to_string())?;
    conn.execute("VACUUM INTO ?1", [dest_str])
        .map_err(|e| format!("backup_database: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{migrations, queries};

    #[test]
    fn export_json_and_backup_database_preserve_all_records() {
        let dir = std::env::temp_dir().join(format!(
            "pomotroid-export-test-{}-{}",
            std::process::id(),
            unix_now()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let active_path = dir.join("pomotroid.db");
        let conn = Connection::open(&active_path).unwrap();
        migrations::run(&conn).unwrap();

        let sid = queries::insert_session_with_reward_rate(&conn, "work", 1500, Some(1200)).unwrap();
        wallet::complete_session(&conn, sid, true).unwrap();
        wallet::spend(&conn, 200, "咖啡", "req-export-1").unwrap();

        let json_path = dir.join("export.json");
        let summary = export_json(&conn, &json_path).unwrap();
        assert_eq!(summary.sessions_count, 1);
        assert_eq!(summary.ledger_count, 2);

        let parsed: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
        assert_eq!(parsed["sessions"].as_array().unwrap().len(), 1);
        assert_eq!(parsed["reward_ledger"].as_array().unwrap().len(), 2);
        assert_eq!(parsed["wallet_summary"]["balance_minor"], 300);

        let backup_path = dir.join("backup.db");
        backup_database(&conn, &active_path, &backup_path).unwrap();
        let backup_conn = Connection::open(&backup_path).unwrap();
        let backed_summary = wallet::summary(&backup_conn).unwrap();
        assert_eq!(backed_summary.balance_minor, 300);
        assert_eq!(backed_summary.income_minor, 500);
        assert_eq!(backed_summary.expense_minor, 200);

        // Guard: refusing to overwrite the live DB file.
        assert_eq!(
            backup_database(&conn, &active_path, &active_path).unwrap_err(),
            "backup_same_as_active_db"
        );

        drop(backup_conn);
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
