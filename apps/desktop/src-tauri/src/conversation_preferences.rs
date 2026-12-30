use super::{
    connected, error, missing, params, storage_error, Connection, Deserialize, Path, Result,
    Serialize,
};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Configuration {
    pub(super) model: String,
    pub(super) effort: String,
}

impl Configuration {
    // The live catalog is checked again at dispatch. Keep retired IDs readable.
    pub(super) fn validate(&self) -> Result<()> {
        if self.model.is_empty()
            || self.model.len() > 200
            || self
                .model
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
            || self.effort.len() > 32
            || !self
                .effort
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return Err(error(
                "invalid_chat_configuration",
                "Choose a valid model and reasoning effort.",
            ));
        }
        Ok(())
    }
}

pub(crate) fn create_columns(conn: &Connection) -> Result<()> {
    if conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversations') WHERE name='chat_model')", [],
        |row| row.get::<_, bool>(0)).map_err(|_| storage_error())? { return Ok(()); }
    conn.execute_batch("ALTER TABLE conversations ADD COLUMN chat_model TEXT;
        ALTER TABLE conversations ADD COLUMN chat_effort TEXT;
        UPDATE conversations SET (chat_model, chat_effort) = (
            SELECT provider_model, reasoning_effort FROM conversation_turns
            WHERE conversation_id=conversations.id AND provider_model <> '' AND reasoning_effort <> ''
            ORDER BY sequence DESC LIMIT 1
        );").map_err(|_| storage_error())
}

pub(crate) fn set(
    project: &Path,
    project_id: &str,
    id: Option<&str>,
    configuration: Configuration,
) -> Result<()> {
    save(
        &connected(project, project_id)?,
        project_id,
        id,
        configuration,
    )
}

pub(crate) fn check(
    conn: &Connection,
    project_id: &str,
    id: &str,
    model: &str,
    effort: &str,
) -> Result<()> {
    let valid: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE project_id=?1 AND id=?2
         AND (chat_model IS NULL OR (chat_model=?3 AND chat_effort=?4)))",
            params![project_id, id, model, effort],
            |row| row.get(0),
        )
        .map_err(|_| storage_error())?;
    if !valid {
        return Err(error(
            "chat_configuration_changed",
            "The conversation settings changed. Reopen the conversation and try again.",
        ));
    }
    Ok(())
}

fn save(
    conn: &Connection,
    project_id: &str,
    id: Option<&str>,
    configuration: Configuration,
) -> Result<()> {
    configuration.validate()?;
    let updated = conn.execute(
        "UPDATE conversations SET chat_model=?3, chat_effort=?4
         WHERE project_id=?1 AND (id=?2 OR (?2 IS NULL AND chat_model IS NULL AND chat_effort IS NULL))",
        params![project_id, id, configuration.model, configuration.effort],
    ).map_err(|_| storage_error())?;
    if updated == 0 && id.is_some() {
        return Err(missing());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_defaults_are_frozen_and_thread_replacement_does_not_change_preferences() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE conversations(id TEXT, project_id TEXT, thread_id TEXT);
            CREATE TABLE conversation_turns(conversation_id TEXT, sequence INTEGER, provider_model TEXT, reasoning_effort TEXT);
            INSERT INTO conversations VALUES ('a','p','old'),('b','p',NULL),('c','other',NULL);
            INSERT INTO conversation_turns VALUES ('a',1,'older','low'),('a',2,'retired','high'),('a',3,NULL,NULL);").unwrap();
        create_columns(&conn).unwrap();
        let choice = |model: &str| Configuration {
            model: model.into(),
            effort: "medium".into(),
        };
        save(&conn, "p", None, choice("first")).unwrap();
        save(&conn, "p", None, choice("changed")).unwrap();
        let read = |id: &str| {
            conn.query_row(
                "SELECT chat_model || ':' || chat_effort FROM conversations WHERE id=?1",
                [id],
                |row| row.get::<_, Option<String>>(0),
            )
            .unwrap()
        };
        assert_eq!(read("a").as_deref(), Some("retired:high"));
        assert_eq!(read("b").as_deref(), Some("first:medium"));
        assert_eq!(read("c"), None);
        assert!(save(&conn, "p", Some("c"), choice("invalid")).is_err());
        save(&conn, "p", Some("a"), choice("selected")).unwrap();
        conn.execute("UPDATE conversations SET thread_id='new' WHERE id='a'", [])
            .unwrap();
        create_columns(&conn).unwrap();
        assert_eq!(read("a").as_deref(), Some("selected:medium"));
        assert!(check(&conn, "p", "a", "selected", "medium").is_ok());
        assert!(check(&conn, "p", "a", "selected", "high").is_err());
        assert_eq!(read("b").as_deref(), Some("first:medium"));
    }
}
