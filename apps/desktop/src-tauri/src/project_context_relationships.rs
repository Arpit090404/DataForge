//! Suggestions are metadata only. A validation measures typed equality, never
//! business meaning. Neither discovery nor review changes an analytical query.
use super::{label, pin, Pin, PAGE_BYTES};
use crate::{analytics, error, now, storage_error, Result};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path};
use uuid::Uuid;

const PEERS: usize = 64;
const PAIRS: usize = 128;
const COUNT_LIMIT: usize = 256;

pub(crate) fn create_tables(conn: &Connection) -> Result<()> {
    // Keep revision references after a source is removed, just like execution pins.
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS context_relationships (
            id TEXT PRIMARY KEY,
            source_id TEXT NOT NULL,
            target_id TEXT NOT NULL CHECK(target_id<>source_id),
            source_column TEXT NOT NULL,
            target_column TEXT NOT NULL,
            data_type TEXT NOT NULL,
            source_fingerprint TEXT NOT NULL,
            target_fingerprint TEXT NOT NULL,
            source_schema TEXT NOT NULL,
            target_schema TEXT NOT NULL,
            source_rep TEXT NOT NULL,
            target_rep TEXT NOT NULL,
            created_at TEXT NOT NULL,
            evidence TEXT CHECK(length(CAST(evidence AS BLOB))<=2048),
            validated_at TEXT,
            decision TEXT CHECK(decision IN ('user_confirmed','rejected')),
            decided_at TEXT,
            failed_check INTEGER NOT NULL DEFAULT 0 CHECK(failed_check IN (0,1)),
            UNIQUE(source_id,target_id,source_column,target_column,source_fingerprint,target_fingerprint,
                   source_schema,target_schema,source_rep,target_rep)
        );
        CREATE INDEX IF NOT EXISTS context_relationship_target ON context_relationships(target_id);
        CREATE INDEX IF NOT EXISTS context_relationship_order ON context_relationships(created_at DESC,id);"
    ).map_err(|_| storage_error())
}

fn stale() -> crate::AppError {
    error(
        "relationship_stale",
        "Verify both registered revisions and rediscover their matching columns.",
    )
}

// Schema comparison is intentionally conservative. No approximate string
// matching or inferred casts turn unrelated columns into an established key.
fn normalized(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

// A generic "id" can also be suggested against "buyer_id" when it belongs
// to buyers.csv. Never use the file name or a matching suffix alone as proof.
fn key_alias(dataset: &str) -> Option<String> {
    let stem = Path::new(dataset).file_stem()?.to_str()?;
    let stem = normalized(stem);
    let singular = stem.strip_suffix('s').unwrap_or(&stem);
    (singular.len() >= 3).then(|| format!("{singular}id"))
}

pub(crate) fn discover(conn: &Connection, dataset_id: &str) -> Result<()> {
    discover_checked(conn, dataset_id, &|| false)
}

pub(super) fn discover_checked(
    conn: &Connection,
    dataset_id: &str,
    cancel: &impl Fn() -> bool,
) -> Result<()> {
    let tx = conn.unchecked_transaction().map_err(|_| storage_error())?;
    let source = pin(&tx, dataset_id)?
        .filter(|p| p.status == "ready")
        .ok_or_else(stale)?;
    let source_name: String = tx
        .query_row("SELECT name FROM datasets WHERE id=?1", [dataset_id], |r| {
            r.get(0)
        })
        .map_err(|_| storage_error())?;
    let mut index = HashMap::new();
    for (name, ty) in &source.columns {
        let key = normalized(name);
        if !key.is_empty() && label(name) == *name {
            if key == "id" {
                if let Some(alias) = key_alias(&source_name) {
                    index.entry((alias, ty)).or_insert_with(Vec::new).push(name);
                }
            }
            index.entry((key, ty)).or_insert_with(Vec::new).push(name);
        }
    }
    let peers = tx
        .prepare(
            "SELECT id,name FROM datasets WHERE id<>?1 ORDER BY registered_at DESC,id LIMIT ?2",
        )
        .map_err(|_| storage_error())?
        .query_map(params![dataset_id, PEERS], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(|_| storage_error())?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| storage_error())?;
    let mut considered = 0;
    let created = now();
    'peers: for (id, target_name) in peers {
        let Some(target) = pin(&tx, &id)?.filter(|p| p.status == "ready") else {
            continue;
        };
        for (other, ty) in &target.columns {
            if label(other) != *other {
                continue;
            }
            let key = normalized(other);
            let alias = (key == "id").then(|| key_alias(&target_name)).flatten();
            let names = index.get(&(key, ty)).into_iter().flatten().chain(
                alias
                    .and_then(|k| index.get(&(k, ty)))
                    .into_iter()
                    .flatten()
                    .filter(|name| normalized(name) != "id"),
            );
            for name in names {
                if considered >= PAIRS {
                    break 'peers;
                }
                considered += 1;
                // Preserve the first orientation, including its user decision.
                // An unmaterialized endpoint is identified by fingerprint and schema.
                let exists: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM context_relationships
                     WHERE (source_id=?1 AND target_id=?2 AND source_column=?3 AND target_column=?4
                         AND source_fingerprint=?5 AND target_fingerprint=?6 AND source_schema=?7 AND target_schema=?8
                         AND source_rep IN ('',?9) AND target_rep IN ('',?10))
                     OR (source_id=?2 AND target_id=?1 AND source_column=?4 AND target_column=?3
                         AND source_fingerprint=?6 AND target_fingerprint=?5 AND source_schema=?8 AND target_schema=?7
                         AND source_rep IN ('',?10) AND target_rep IN ('',?9)))",
                    params![dataset_id,id,name,other,source.fingerprint,target.fingerprint,source.schema_digest,
                        target.schema_digest,source.representation,target.representation],|row|row.get(0)
                ).map_err(|_| storage_error())?;
                if exists {
                    continue;
                }
                tx.execute("INSERT INTO context_relationships(id,source_id,target_id,source_column,target_column,
                    data_type,source_fingerprint,target_fingerprint,source_schema,target_schema,source_rep,target_rep,created_at)
                    VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
                    params![Uuid::new_v4().to_string(),dataset_id,id,name,other,ty,source.fingerprint,
                        target.fingerprint,source.schema_digest,target.schema_digest,source.representation,
                        target.representation,created]).map_err(|_| storage_error())?;
            }
        }
    }
    if cancel() {
        return Err(error("cancelled", "Relationship discovery cancelled."));
    }
    tx.commit().map_err(|_| storage_error())
}

#[derive(Deserialize, Serialize)]
struct Evidence {
    method: String,
    source_representation_id: String,
    target_representation_id: String,
    source_rows: u64,
    target_rows: u64,
    source_nulls: u64,
    target_nulls: u64,
    source_distinct: u64,
    target_distinct: u64,
    matched_source_rows: u64,
    matched_target_rows: u64,
    shared_distinct: u64,
    join_rows: u64,
    source_inclusion: Option<f64>,
    target_inclusion: Option<f64>,
    cardinality: Option<String>,
}

impl Evidence {
    fn classification(&self, ty: &str) -> &'static str {
        let smaller = self.source_distinct.min(self.target_distinct);
        if self.method != "exact" || smaller == 0 {
            return "candidate";
        }
        if self.shared_distinct == 0 {
            return "rejected";
        }
        // Validation establishes only complete non-null inclusion in at least
        // one direction. Single-value and Boolean matches are too weak.
        if self.shared_distinct == smaller && smaller >= 2 && ty != "boolean" {
            return "validated";
        }
        "candidate"
    }
}

struct Endpoint {
    id: String,
    column: String,
    fingerprint: String,
    schema: String,
    rep: String,
}

impl Endpoint {
    fn matches(&self, pin: &Pin, ty: &str) -> bool {
        pin.status == "ready"
            && pin.fingerprint == self.fingerprint
            && pin.schema_digest == self.schema
            && (self.rep.is_empty() || self.rep == pin.representation)
            && pin
                .columns
                .iter()
                .any(|(name, t)| name == &self.column && t == ty)
    }
    fn display(&self) -> Value {
        json!({"dataset_id":self.id,"column":label(&self.column),"source_fingerprint":self.fingerprint,
               "schema_digest":self.schema,"representation_id":(!self.rep.is_empty()).then_some(&self.rep)})
    }
    fn key(&self) -> (&str, &str, &str) {
        (&self.id, &self.fingerprint, &self.column)
    }
}

struct Relationship {
    id: String,
    source: Endpoint,
    target: Endpoint,
    ty: String,
    evidence: Option<Evidence>,
    validated_at: Option<String>,
    decision: Option<String>,
    decided_at: Option<String>,
    failed: bool,
}

type Pins = HashMap<String, Option<Pin>>;
impl Relationship {
    fn read(r: &Row<'_>) -> rusqlite::Result<Self> {
        let source = Endpoint {
            id: r.get("source_id")?,
            column: r.get("source_column")?,
            fingerprint: r.get("source_fingerprint")?,
            schema: r.get("source_schema")?,
            rep: r.get("source_rep")?,
        };
        let target = Endpoint {
            id: r.get("target_id")?,
            column: r.get("target_column")?,
            fingerprint: r.get("target_fingerprint")?,
            schema: r.get("target_schema")?,
            rep: r.get("target_rep")?,
        };
        let evidence = r
            .get::<_, Option<String>>("evidence")?
            .map(|s| serde_json::from_str(&s))
            .transpose()
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        Ok(Self {
            id: r.get("id")?,
            source,
            target,
            ty: r.get("data_type")?,
            evidence,
            validated_at: r.get("validated_at")?,
            decision: r.get("decision")?,
            decided_at: r.get("decided_at")?,
            failed: r.get("failed_check")?,
        })
    }

    fn load(conn: &Connection, id: &str) -> Result<Self> {
        conn.query_row(
            "SELECT * FROM context_relationships WHERE id=?1",
            [id],
            Self::read,
        )
        .optional()
        .map_err(|_| storage_error())?
        .ok_or_else(|| {
            error(
                "relationship_missing",
                "Choose a relationship from the current project's discovery results.",
            )
        })
    }

    fn current(&self, conn: &Connection, pins: &mut Pins) -> Result<bool> {
        for end in [&self.source, &self.target] {
            if !pins.contains_key(&end.id) {
                pins.insert(end.id.clone(), pin(conn, &end.id)?);
            }
            if !pins[&end.id]
                .as_ref()
                .is_some_and(|p| end.matches(p, &self.ty))
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn computed(&self) -> &'static str {
        self.evidence
            .as_ref()
            .map_or("candidate", |e| e.classification(&self.ty))
    }

    fn state(&self, conn: &Connection, pins: &mut Pins) -> Result<&'static str> {
        if self.failed || !self.current(conn, pins)? {
            return Ok("stale");
        }
        let computed = self.computed();
        Ok(match self.decision.as_deref() {
            Some("rejected") => "rejected",
            Some("user_confirmed") if computed != "rejected" => "user_confirmed",
            _ => computed,
        })
    }

    fn display(&self, state: &str) -> Value {
        let expansion = self
            .evidence
            .as_ref()
            .map(|e| e.join_rows > e.matched_source_rows || e.join_rows > e.matched_target_rows);
        json!({"relationship_id":self.id,"source":self.source.display(),"target":self.target.display(),
            "data_type":self.ty,"state":state,"computed_state":self.computed(),"user_decision":self.decision,
            "decided_at":self.decided_at,"last_validated_at":self.validated_at,"evidence":self.evidence,
            "established":matches!(state,"validated"|"user_confirmed"),"automatic_join":false,
            "discovery_method":if normalized(&self.source.column)==normalized(&self.target.column) {
                "normalized_column_name_and_equal_type"
            } else {"dataset_stem_id_alias_and_equal_type"},"relationship_type":"non_null_equality",
            "equality_type":analytics::notebook_sql_type(&self.ty),"join_expansion":expansion,
            "inclusion_basis":"shared distinct keys / non-null distinct keys on each side"})
    }
}

pub(crate) fn overview(conn: &Connection) -> Result<Value> {
    let mut counts = json!({"candidate":0,"validated":0,"user_confirmed":0,"rejected":0,"stale":0,"truncated":false});
    let mut pins = Pins::new();
    let mut stmt = conn
        .prepare("SELECT * FROM context_relationships ORDER BY created_at DESC,id LIMIT ?1")
        .map_err(|_| storage_error())?;
    let rows = stmt
        .query_map([COUNT_LIMIT + 1], Relationship::read)
        .map_err(|_| storage_error())?;
    for (i, row) in rows.enumerate() {
        if i == COUNT_LIMIT {
            counts["truncated"] = json!(true);
            break;
        }
        let state = row.map_err(|_| storage_error())?.state(conn, &mut pins)?;
        counts[state] = json!(counts[state].as_u64().unwrap_or(0) + 1);
    }
    Ok(counts)
}

pub(crate) fn page(
    conn: &Connection,
    dataset_id: Option<&str>,
    id: Option<&str>,
    offset: u32,
) -> Result<Value> {
    let tx = conn.unchecked_transaction().map_err(|_| storage_error())?;
    let mut stmt = tx
        .prepare(
            "SELECT * FROM context_relationships WHERE (?1 IS NULL OR source_id=?1 OR target_id=?1)
        AND (?2 IS NULL OR id=?2) ORDER BY created_at DESC,id LIMIT 13 OFFSET ?3",
        )
        .map_err(|_| storage_error())?;
    let rows = stmt
        .query_map(params![dataset_id, id, offset], Relationship::read)
        .map_err(|_| storage_error())?;
    let mut pins = Pins::new();
    let mut items = Vec::new();
    let mut remaining = PAGE_BYTES - 512;
    let mut next = None;
    for row in rows {
        let rel = row.map_err(|_| storage_error())?;
        let item = rel.display(rel.state(&tx, &mut pins)?);
        let bytes = item.to_string().len() + 1;
        if bytes > remaining || items.len() == 12 {
            if items.is_empty() {
                return Err(storage_error());
            }
            next = Some(offset as u64 + items.len() as u64);
            break;
        }
        remaining -= bytes;
        items.push(item);
    }
    Ok(
        json!({"context_version":1,"relationships":items,"next_offset":next,"freshness_check":"metadata_only",
        "discovery_limits":{"recent_peers_per_dataset":PEERS,"matching_pairs_per_dataset":PAIRS},
        "validation_scope":"Exact non-null inclusion in at least one direction. Verify meaning, current versions and expansion before joining."}),
    )
}

pub(crate) fn decide(conn: &Connection, id: &str, decision: &str) -> Result<()> {
    let value = match decision {
        "clear" => None,
        "user_confirmed" | "rejected" => Some(decision),
        _ => {
            return Err(error(
                "invalid_relationship_decision",
                "Choose confirm, reject or clear.",
            ))
        }
    };
    let tx = conn.unchecked_transaction().map_err(|_| storage_error())?;
    let rel = Relationship::load(&tx, id)?;
    let mut pins = Pins::new();
    if rel.failed || !rel.current(&tx, &mut pins)? {
        return Err(stale());
    }
    if value == Some("user_confirmed") && rel.computed() == "rejected" {
        return Err(error(
            "relationship_disjoint",
            "The current columns have no matching keys.",
        ));
    }
    tx.execute("UPDATE context_relationships SET decision=?1,decided_at=?2,source_rep=?3,target_rep=?4 WHERE id=?5",
        params![value,now(),pins[&rel.source.id].as_ref().map(|p|&p.representation),
            pins[&rel.target.id].as_ref().map(|p|&p.representation),id]).map_err(|_|storage_error())?;
    tx.commit().map_err(|_| storage_error())
}

pub(crate) fn validate(
    conn: &Connection,
    project: &Path,
    id: &str,
    control: &analytics::AnalyticsControl,
    cancel: &(impl Fn() -> bool + Sync),
) -> Result<Value> {
    let rel = Relationship::load(conn, id)?;
    if !rel.current(conn, &mut Pins::new())? {
        return Err(stale());
    }
    // Materialization can create representation records. Never hold a SQLite
    // snapshot over DuckDB work. Recheck both pins in the publishing transaction.
    let result =
        analytics::context::compare(project, rel.source.key(), rel.target.key(), control, cancel);
    let data = match result {
        Ok(v) => v,
        Err(err) => {
            if matches!(
                err.code,
                "file_changed" | "source_changed" | "source_unreadable" | "file_missing"
            ) {
                conn.execute(
                    "UPDATE context_relationships SET failed_check=1 WHERE id=?1",
                    [id],
                )
                .map_err(|_| storage_error())?;
            }
            return Err(err);
        }
    };
    let evidence: Evidence = serde_json::from_value(data).map_err(|_| storage_error())?;
    let tx = conn.unchecked_transaction().map_err(|_| storage_error())?;
    let rel = Relationship::load(&tx, id)?;
    let mut pins = Pins::new();
    if !rel.current(&tx, &mut pins)?
        || evidence.method != "exact"
        || pins[&rel.source.id].as_ref().is_none_or(|p| {
            p.representation.is_empty() || p.representation != evidence.source_representation_id
        })
        || pins[&rel.target.id].as_ref().is_none_or(|p| {
            p.representation.is_empty() || p.representation != evidence.target_representation_id
        })
    {
        return Err(stale());
    }
    let raw = serde_json::to_string(&evidence).map_err(|_| storage_error())?;
    tx.execute(
        "UPDATE context_relationships SET evidence=?1,source_rep=?2,target_rep=?3,
        validated_at=?4,failed_check=0 WHERE id=?5",
        params![
            raw,
            evidence.source_representation_id,
            evidence.target_representation_id,
            now(),
            id
        ],
    )
    .map_err(|_| storage_error())?;
    if cancel() {
        return Err(error("cancelled", "Relationship validation was cancelled."));
    }
    tx.commit().map_err(|_| storage_error())?;
    page(conn, None, Some(id), 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn relationship_discovery_validation_review_and_stale_reopen() {
        let root = std::env::temp_dir().join(format!("df-relationships-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let project = crate::create_project_inner("Relationships", root.to_str().unwrap())
            .unwrap()
            .project;
        let path = Path::new(&project.path);
        let orders = root.join("orders.csv");
        let buyers = root.join("buyers.csv");
        fs::write(&orders,"Buyer_ID,region,unrelated,partial,wrong_type\n10,west,10,10,1\n10,west,20,20,2\n20,east,30,30,3\n,east,40,40,4\n").unwrap();
        fs::write(&buyers,"id,region,unrelated,partial,wrong_type\n10,west,600,10,blue\n20,west,700,65,green\n30,east,800,70,red\n").unwrap();
        let a = crate::register_csv_inner(path, orders.to_str().unwrap()).unwrap();
        let b = crate::register_csv_inner(path, buyers.to_str().unwrap()).unwrap();
        let conn = crate::db(path).unwrap();
        discover(&conn, &a.id).unwrap();
        discover(&conn, &b.id).unwrap();
        let list = page(&conn, Some(&a.id), None, 0).unwrap();
        assert!(list.to_string().len() <= PAGE_BYTES);
        let items = list["relationships"].as_array().unwrap();
        assert_eq!(items.len(), 4);
        assert!(items.iter().all(|r| r["state"] == "candidate"
            && r["evidence"].is_null()
            && r["established"] == false
            && r["automatic_join"] == false));
        let find = |name: &str| {
            items
                .iter()
                .find(|r| r["source"]["column"] == name)
                .unwrap()["relationship_id"]
                .as_str()
                .unwrap()
        };
        let id = find("Buyer_ID");
        let get = |conn: &Connection, id: &str| {
            page(conn, None, Some(id), 0).unwrap()["relationships"][0].clone()
        };
        let control = analytics::AnalyticsControl::default();
        let check = |id: &str| {
            validate(&conn, path, id, &control, &|| false).unwrap()["relationships"][0].clone()
        };
        let fk = check(id);
        assert_eq!(fk["target"]["column"], "id");
        assert_eq!(
            fk["discovery_method"],
            "dataset_stem_id_alias_and_equal_type"
        );
        assert_eq!(fk["state"], "validated");
        assert_eq!(fk["evidence"]["source_nulls"], 1);
        assert_eq!(fk["evidence"]["cardinality"], "many_to_one");
        assert_eq!(fk["evidence"]["target_distinct"], 3);
        assert_eq!(fk["evidence"]["source_inclusion"], 1.0);
        assert_eq!(fk["evidence"]["method"], "exact");
        assert_eq!(
            fk["source"]["representation_id"],
            fk["evidence"]["source_representation_id"]
        );
        assert_eq!(
            fk["target"]["representation_id"],
            fk["evidence"]["target_representation_id"]
        );
        assert_eq!(fk["established"], true);
        assert_eq!(fk["automatic_join"], false);
        assert!(validate(&conn, path, id, &control, &|| true).is_err());
        assert_eq!(get(&conn, id), fk);
        let expanded = check(find("region"));
        assert_eq!(expanded["evidence"]["cardinality"], "many_to_many");
        assert_eq!(expanded["evidence"]["join_rows"], 6);
        assert_eq!(expanded["join_expansion"], true);
        assert_eq!(expanded["automatic_join"], false);
        assert!(!expanded.to_string().contains("west"));
        assert_eq!(check(find("unrelated"))["state"], "rejected");
        assert!(decide(&conn, find("unrelated"), "user_confirmed").is_err());
        let partial = check(find("partial"));
        assert_eq!(partial["state"], "candidate");
        assert_eq!(partial["established"], false);
        let summary = overview(&conn).unwrap();
        assert_eq!(summary["validated"], 2);
        assert_eq!(summary["rejected"], 1);
        assert_eq!(summary["candidate"], 1);
        assert!(summary.to_string().len() <= 400);
        decide(&conn, id, "rejected").unwrap();
        assert_eq!(get(&conn, id)["computed_state"], "validated");
        assert_eq!(get(&conn, id)["state"], "rejected");
        decide(&conn, id, "clear").unwrap();
        assert_eq!(get(&conn, id)["state"], "validated");
        decide(&conn, id, "user_confirmed").unwrap();
        discover(&conn, &a.id).unwrap();
        discover(&conn, &b.id).unwrap();
        assert_eq!(
            page(&conn, None, None, 0).unwrap()["relationships"]
                .as_array()
                .unwrap()
                .len(),
            4
        );
        assert_eq!(overview(&conn).unwrap()["user_confirmed"], 1);
        drop(conn);
        let conn = crate::db(path).unwrap();
        assert_eq!(get(&conn, id)["state"], "user_confirmed");
        assert_eq!(get(&conn, id)["evidence"], fk["evidence"]);
        conn.execute(
            "UPDATE representations SET status='stale' WHERE id=?1",
            [fk["source"]["representation_id"].as_str().unwrap()],
        )
        .unwrap();
        assert_eq!(get(&conn, id)["state"], "stale");
        assert_eq!(get(&conn, id)["established"], false);
        assert!(decide(&conn, id, "user_confirmed").is_err());
        conn.execute(
            "UPDATE representations SET status='ready' WHERE id=?1",
            [fk["source"]["representation_id"].as_str().unwrap()],
        )
        .unwrap();
        fs::rename(&buyers, root.join("moved.csv")).unwrap();
        let old = get(&conn, id);
        assert_eq!(old["state"], "stale");
        assert_eq!(old["user_decision"], "user_confirmed");
        assert_eq!(old["established"], false);
        assert_eq!(overview(&conn).unwrap()["stale"], 4);
        assert!(validate(&conn, path, id, &control, &|| false).is_err());
    }
}
