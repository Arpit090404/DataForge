use rusqlite::{Connection, OptionalExtension};
use std::path::Path;
use uuid::Uuid;

use super::context::{self, Selection};
use crate::{error, Result};

const PREFIX: &str = "@{dataset:";
const MAX_LABEL_BYTES: usize = 255;

/// Parse the versioned inline reference without trusting its display label for lookup.
/// The label is retained only so historical messages remain readable after rename/removal.
pub(super) fn resolve(conn: &Connection, project_id: &str, text: &str) -> Result<(String, Vec<Selection>)> {
    let mut resources = Vec::new();
    let display = render_mentions(text, |display, id, label| {
        let selection = Selection::Dataset { id: id.to_owned() };
        if !resources.contains(&selection) {
            let snapshot = context::resolve_mention(conn, project_id, &selection)?;
            if snapshot["status"] == "missing" {
                return Err(missing());
            }
            resources.push(selection);
        }
        display.push('@');
        display.push_str(label);
        Ok(())
    })?;
    Ok((display, resources))
}

/// Send a registered tool ID and local path for explicit dataset mentions.
/// Keep the original tokens in the saved message for historical display.
pub(super) fn native_text(conn: &Connection, text: &str) -> Result<String> {
    render_mentions(text, |display, id, _| {
        let source: Option<(String, String)> = conn.query_row(
            "SELECT name,path FROM datasets WHERE id=?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional().map_err(|_| crate::storage_error())?;
        let (name, registered_path) = source.ok_or_else(missing)?;
        let path = Path::new(&registered_path);
        if !path.is_absolute() || !path.is_file() {
            return Err(missing());
        }
        let reference = serde_json::json!({"dataset": name, "dataset_id": id, "local_path": crate::shown(path)});
        display.push_str(&reference.to_string());
        Ok(())
    })
}

fn render_mentions(text: &str, mut append: impl FnMut(&mut String, &str, &str) -> Result<()>) -> Result<String> {
    let mut display = String::with_capacity(text.len());
    let mut remaining = text;
    while let Some(offset) = remaining.find(PREFIX) {
        display.push_str(&remaining[..offset]);
        let token = &remaining[offset + PREFIX.len()..];
        let close = token.find('}').ok_or_else(invalid)?;
        let (id, label_hex) = token[..close].split_once('|').ok_or_else(invalid)?;
        let uuid = Uuid::parse_str(id).map_err(|_| invalid())?;
        if uuid.to_string() != id { return Err(invalid()); }
        let label = decode_label(label_hex)?;
        append(&mut display, id, &label)?;
        remaining = &token[close + 1..];
    }
    display.push_str(remaining);
    Ok(display)
}

pub(super) fn display_history(text: &str) -> String {
    let mut display = String::with_capacity(text.len());
    let mut remaining = text;
    while let Some(offset) = remaining.find(PREFIX) {
        display.push_str(&remaining[..offset]);
        let token = &remaining[offset + PREFIX.len()..];
        let Some(close) = token.find('}') else { display.push_str(&remaining[offset..]); return display; };
        let valid = token[..close].split_once('|').and_then(|(id, hex)|
            Uuid::parse_str(id).ok().filter(|uuid| uuid.to_string() == id)
                .and_then(|_| decode_label(hex).ok()));
        if let Some(label) = valid { display.push('@'); display.push_str(&label); }
        else { display.push_str(PREFIX); display.push_str(&token[..=close]); }
        remaining = &token[close + 1..];
    }
    display.push_str(remaining);
    display
}

fn invalid() -> crate::AppError {
    error("conversation_mention_invalid", "A dataset mention is malformed. Remove it and choose a current source again.")
}

fn missing() -> crate::AppError {
    error("conversation_mention_missing", "A mentioned dataset is missing. Remove or replace its reference before sending.")
}

fn decode_label(hex: &str) -> Result<String> {
    if hex.is_empty() || hex.len() % 2 != 0 || hex.len() > MAX_LABEL_BYTES * 2 || !hex.is_ascii() { return Err(invalid()); }
    let bytes = hex.as_bytes().chunks_exact(2).map(|pair| {
        let high = (pair[0] as char).to_digit(16).ok_or_else(invalid)?;
        let low = (pair[1] as char).to_digit(16).ok_or_else(invalid)?;
        Ok(((high << 4) | low) as u8)
    }).collect::<Result<Vec<_>>>()?;
    let label = String::from_utf8(bytes).map_err(|_| invalid())?;
    if label.chars().any(char::is_control) { return Err(invalid()); }
    Ok(label)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    struct Fixture { root: PathBuf, path: PathBuf, project_id: String, conversation_id: String, datasets: Vec<String> }
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("chat-mentions-{}", Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            let project = crate::create_project_inner("Mentions", root.to_str().unwrap()).unwrap().project;
            let path = PathBuf::from(&project.path);
            let conversation_id = super::super::create(&path, &project.id).unwrap().summary.id;
            let mut datasets = Vec::new();
            for folder in ["one", "two"] {
                let dir = root.join(folder); fs::create_dir(&dir).unwrap();
                let csv = dir.join("Sales.csv"); fs::write(&csv, "region,revenue\nwest,5\n").unwrap();
                datasets.push(crate::register_csv_inner(&path, csv.to_str().unwrap()).unwrap().id);
            }
            Self { root, path, project_id: project.id, conversation_id, datasets }
        }
        fn token(&self, index: usize) -> String {
            let label = "Sales.csv".as_bytes().iter().map(|byte| format!("{byte:02x}")).collect::<String>();
            format!("@{{dataset:{}|{label}}}", self.datasets[index])
        }
    }
    impl Drop for Fixture { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.root); } }

    #[test]
    fn native_mentions_send_registered_paths_without_reading_csv_contents() {
        let f = Fixture::new();
        let conn = crate::db(&f.path).unwrap();
        let message = format!("Compare {} and {}", f.token(0), f.token(1));
        let wire = native_text(&conn, &message).unwrap();
        let (first, second) = wire.strip_prefix("Compare ").unwrap().split_once(" and ").unwrap();
        for (index, (reference, folder)) in [(first, "one"), (second, "two")].into_iter().enumerate() {
            let reference: serde_json::Value = serde_json::from_str(reference).unwrap();
            assert_eq!(reference["dataset"], "Sales.csv");
            assert_eq!(reference["dataset_id"], f.datasets[index]);
            let path = PathBuf::from(reference["local_path"].as_str().unwrap());
            assert_eq!(path, f.root.join(folder).join("Sales.csv"));
        }
        assert!(!wire.contains("west,5"));
        let follow_up = native_text(&conn, &format!("{} for this.", f.token(1))).unwrap();
        assert!(follow_up.ends_with(" for this."));
        assert_eq!(display_history(&message), "Compare @Sales.csv and @Sales.csv");
        assert_eq!(native_text(&conn, "Just text").unwrap(), "Just text");

        fs::remove_file(f.root.join("two").join("Sales.csv")).unwrap();
        assert_eq!(native_text(&conn, &message).unwrap_err().code, "conversation_mention_missing");
        let foreign = format!("@{{dataset:{}|53616c65732e637376}}", Uuid::new_v4());
        assert_eq!(native_text(&conn, &foreign).unwrap_err().code, "conversation_mention_missing");
    }

    #[test]
    fn duplicate_labels_keep_distinct_ids_and_removed_sources_fail_closed() {
        let f = Fixture::new();
        let conn = crate::db(&f.path).unwrap();
        let message = format!("Compare {} and {} then {}",f.token(0),f.token(1),f.token(0));
        let (display,selected) = resolve(&conn,&f.project_id,&message).unwrap();
        assert_eq!(display,"Compare @Sales.csv and @Sales.csv then @Sales.csv");
        assert_eq!(selected.len(),2);
        assert_ne!(selected[0],selected[1]);
        conn.execute("DELETE FROM datasets WHERE id=?1",[&f.datasets[1]]).unwrap();
        assert_eq!(resolve(&conn,&f.project_id,&message).unwrap_err().code,"conversation_mention_missing");
        assert_eq!(display_history(&message),display);
    }

    #[test]
    fn mentions_merge_with_persistent_and_temporary_context_once() {
        let f = Fixture::new();
        let first = Selection::Dataset { id: f.datasets[0].clone() };
        let second = Selection::Dataset { id: f.datasets[1].clone() };
        super::super::context::persistent::add(&f.path,&f.project_id,&f.conversation_id,first.clone(),0).unwrap();
        super::super::context::set(&f.path,&f.project_id,&f.conversation_id,vec![second.clone()]).unwrap();
        let conn = crate::db(&f.path).unwrap();
        let evidence = super::super::context::assemble_mentioned(&conn,None,&f.project_id,&f.conversation_id,
            24 * 1024,false,&[first,second]).unwrap();
        assert_eq!(evidence.pins.len(),2);
        assert_eq!(serde_json::to_value(&evidence.pins[0]).unwrap()["selection"]["id"],f.datasets[0]);
        assert_eq!(serde_json::to_value(&evidence.pins[1]).unwrap()["selection"]["id"],f.datasets[1]);
        assert_eq!(evidence.scoped_manifest(&conn,&f.conversation_id).unwrap_err().code,
            "conversation_grant_consent_required");
        drop(conn);
        super::super::context::persistent::add(&f.path,&f.project_id,&f.conversation_id,
            Selection::Dataset { id:f.datasets[1].clone() },1).unwrap();
        let conn = crate::db(&f.path).unwrap();
        let evidence = super::super::context::assemble_mentioned(&conn,None,&f.project_id,&f.conversation_id,
            24 * 1024,false,&[]).unwrap();
        assert_eq!(evidence.scoped_manifest(&conn,&f.conversation_id).unwrap().0.len(),2);
    }

    #[test]
    fn malformed_or_foreign_tokens_cannot_resolve() {
        let f = Fixture::new();
        let conn = crate::db(&f.path).unwrap();
        assert_eq!(resolve(&conn,&f.project_id,"@{dataset:bad|53414c4553}").unwrap_err().code,"conversation_mention_invalid");
        let other = Fixture::new();
        assert_eq!(resolve(&conn,&f.project_id,&other.token(0)).unwrap_err().code,"conversation_mention_missing");
    }
}
