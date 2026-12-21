use std::io::Read;

use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

use crate::{analytics::{self, ResultColumn}, error, storage_error, Result};

pub(super) const MAX_SCHEMA_BYTES: usize = 16 * 1024;
const SCHEMA_VERSION: u32 = 1;

pub(super) fn create_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS dataset_source_schemas (
            dataset_id TEXT NOT NULL REFERENCES datasets(id) ON DELETE CASCADE,
            source_fingerprint TEXT NOT NULL,
            schema_version INTEGER NOT NULL,
            schema_json TEXT,
            PRIMARY KEY (dataset_id, source_fingerprint, schema_version)
        )",
    ).map_err(|_| storage_error())
}

pub(super) fn probe(
    reader: impl Read,
    size: u64,
    fingerprint: &str,
    check: impl Fn() -> Result<()>,
) -> Result<Option<String>> {
    if size > analytics::MAX_SOURCE_BYTES {
        return Ok(None);
    }
    // Infer from the same bytes whose fingerprint is verified, never from an unchecked reopen.
    let mut reader = reader.take(size + 1);
    let mut bytes = Vec::new();
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        check()?;
        let read = reader.read(&mut buffer)
            .map_err(|_| error("source_unreadable", "The registered source could not be read. Check the file and try again."))?;
        if read == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..read]);
        hash.update(&buffer[..read]);
    }
    if bytes.len() as u64 != size || format!("{:x}", hash.finalize()) != fingerprint {
        return Err(error("source_changed", "The source changed while its schema was being read. Verify the registered file and try again."));
    }
    let columns = match analytics::infer_registered_schema(&bytes, check) {
        Ok(columns) => columns,
        Err(err) if matches!(err.code, "invalid_csv" | "malformed_csv" | "dataset_limit") => return Ok(None),
        Err(err) => return Err(err),
    };
    let raw = serde_json::to_string(&columns).map_err(|_| storage_error())?;
    Ok((raw.len() <= MAX_SCHEMA_BYTES).then_some(raw))
}

pub(super) fn store(conn: &Connection, id: &str, fingerprint: &str, raw: Option<&str>) -> Result<()> {
    conn.execute(
        "INSERT INTO dataset_source_schemas (dataset_id, source_fingerprint, schema_version, schema_json)
         SELECT id, fingerprint, ?3, ?4 FROM datasets WHERE id=?1 AND fingerprint=?2
         ON CONFLICT (dataset_id, source_fingerprint, schema_version) DO UPDATE SET schema_json=excluded.schema_json",
        params![id, fingerprint, SCHEMA_VERSION, raw],
    ).map(|_| ()).map_err(|_| storage_error())
}

pub(super) fn parse(raw: &str) -> Option<Vec<ResultColumn>> {
    let columns = serde_json::from_str::<Vec<ResultColumn>>(raw).ok()?;
    (!columns.is_empty() && columns.len() <= crate::MAX_COLUMNS
        && columns.iter().all(|column| !column.name.is_empty() && !column.data_type.is_empty()))
        .then_some(columns)
}

// Outer None means an older registration or an invalid cache. An explicit SQL NULL means
// the verified revision was probed and could not produce a bounded analytical schema.
pub(super) fn cached(conn: &Connection, id: &str, fingerprint: &str) -> Result<Option<Option<Vec<ResultColumn>>>> {
    let row = conn.query_row(
        "SELECT schema_json IS NULL,
            CASE WHEN length(CAST(schema_json AS BLOB))<=?4 THEN schema_json END
         FROM dataset_source_schemas WHERE dataset_id=?1 AND source_fingerprint=?2 AND schema_version=?3",
        params![id, fingerprint, SCHEMA_VERSION, MAX_SCHEMA_BYTES],
        |row| Ok((row.get::<_, bool>(0)?, row.get::<_, Option<String>>(1)?)),
    ).optional().map_err(|_| storage_error())?;
    Ok(match row {
        Some((true, _)) => Some(None),
        Some((false, Some(raw))) => parse(&raw).map(Some),
        _ => None,
    })
}
