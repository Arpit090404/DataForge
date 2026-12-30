use rusqlite::{params, Connection, OptionalExtension};

use crate::{storage_error, Result};

use super::{mentions, MAX_TITLE_BYTES};

const PREFIX: &str = "DataForge-Title-v1: ";
const MAX_FRAME_TITLE_BYTES: usize = 512;
pub(super) const INSTRUCTIONS: &str = "## First reply metadata\n\nChoose a plain-text conversation title of three to six words based on the initial topic already disclosed below. Avoid source values, citations, and sensitive details. Prepend a line starting with DataForge-Title-v1: followed by one space and the title. Add one blank line, then give the reply exactly as specified below, including any required fenced response object.\n\n";

pub(crate) fn create_column(conn: &Connection) -> Result<()> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversations') WHERE name='title_finalized')",
        [], |row| row.get(0),
    ).map_err(|_| storage_error())?;
    if exists { return Ok(()); }
    // Older projects have no rename history. Preserve their current titles, even the default.
    conn.execute_batch(
        "ALTER TABLE conversations ADD COLUMN title_finalized INTEGER NOT NULL DEFAULT 1
         CHECK(title_finalized IN (0,1));",
    ).map_err(|_| storage_error())
}

pub(super) fn pending(conn: &Connection, id: &str) -> Result<bool> {
    conn.query_row(
        "SELECT title_finalized=0 AND NOT EXISTS (
            SELECT 1 FROM conversation_messages WHERE conversation_id=?1 AND role='assistant')
         FROM conversations WHERE id=?1",
        [id], |row| row.get(0),
    ).optional().map(|pending| pending.unwrap_or(false)).map_err(|_| storage_error())
}

pub(super) fn split_reply(raw: &str) -> (&str, Option<String>) {
    let Some((line, rest)) = raw.split_once('\n') else { return (raw, None) };
    let Some(candidate) = line.trim_end_matches('\r').strip_prefix(PREFIX) else { return (raw, None) };
    let Some(answer) = rest.strip_prefix('\n').or_else(|| rest.strip_prefix("\r\n")) else { return (raw, None) };
    // The marker, one bounded line and blank separator constitute the metadata frame.
    // A syntactically framed title can be unusable while its answer still succeeds.
    if candidate.len() > MAX_FRAME_TITLE_BYTES || candidate.chars().any(char::is_control) {
        return (raw, None);
    }
    (answer, valid_title(candidate))
}

fn valid_title(value: &str) -> Option<String> {
    let words: Vec<_> = value.split_whitespace().take(7).collect();
    if value.len() > MAX_TITLE_BYTES || !(3..=6).contains(&words.len()) || !words.iter().all(|word|
        word.chars().any(char::is_alphanumeric)
        && word.chars().all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '\'' | '’'))) {
        return None;
    }
    Some(words.join(" "))
}

fn fallback(subject: &str) -> String {
    let subject = mentions::display_history(subject);
    let mut length = 0;
    let words: Vec<_> = subject.split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty() && word.len() <= (MAX_TITLE_BYTES - 12))
        .skip_while(|word| matches!(word.to_ascii_lowercase().as_str(),
            "please" | "can" | "could" | "would" | "you" | "show" | "give" | "me" | "tell"))
        .take(6)
        .take_while(|word| {
            length += word.len() + 1;
            length <= MAX_TITLE_BYTES - 12
        }).collect();
    match words.as_slice() {
        [] => "Initial Data Discussion".to_owned(),
        [one] => format!("Explore {one} Data"),
        [one, two] => format!("Explore {one} {two}"),
        _ => {
            let joined = words.join(" ");
            let mut chars = joined.chars();
            chars.next().unwrap().to_uppercase().chain(chars).collect()
        }
    }
}

// Native thread/name/set requires a caller-provided name. Keep the title local
// and make the existing conversation flag the sole authority across thread changes.
fn native_title(subject: &str) -> Option<String> {
    let display = mentions::display_history(subject);
    let words = display.split_whitespace()
        .take(32)
        .filter(|word| !word.starts_with('@'))
        .take_while(|word| {
            let lower = word.to_ascii_lowercase();
            !word.contains(['=', '/', '\\', '@', ':']) &&
                !["password", "secret", "token", "credential", "api_key", "api-key", "bearer", "sk-"]
                    .iter().any(|marker| lower.contains(marker))
        })
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty() && word.len() <= 40)
        .skip_while(|word| matches!(word.to_ascii_lowercase().as_str(),
            "hi" | "hello" | "hey" | "there" | "thanks" | "thank" | "you" | "ok" | "okay" |
            "please" | "can" | "could" | "would" | "show" | "give" | "me" | "tell" | "a" | "the"))
        .take(6)
        .collect::<Vec<_>>();
    let topic = words.join(" ");
    if matches!(topic.to_ascii_lowercase().as_str(),
        "" | "good morning" | "good evening" | "good afternoon" | "how are you" | "help" | "test" |
        "new conversation" | "data analysis") {
        return None;
    }
    let title = fallback(&topic);
    (title != "Initial Data Discussion" && title.len() <= MAX_TITLE_BYTES).then_some(title)
}

pub(super) fn assign_native(conn: &Connection, id: &str, subject: &str) -> Result<()> {
    if let Some(title) = native_title(subject) {
        conn.execute(
            "UPDATE conversations SET title=?1,title_finalized=1 WHERE id=?2 AND title_finalized=0",
            params![title, id],
        ).map_err(|_| storage_error())?;
    }
    Ok(())
}

pub(super) fn assign_after_reply(
    conn: &Connection, id: &str, turn: &str, suggested: Option<String>, request_subject: &str,
) -> Result<()> {
    let first_subject = conn.query_row(
        "SELECT body FROM conversation_messages
         WHERE conversation_id=?1 AND role='user' ORDER BY sequence LIMIT 1",
        [id], |row| row.get::<_, String>(0),
    ).optional().map_err(|_| storage_error())?;
    let mut title = suggested.unwrap_or_else(|| fallback(first_subject.as_deref().unwrap_or(request_subject)));
    if title.len() > MAX_TITLE_BYTES {
        title = "Initial Data Discussion".to_owned();
    }
    conn.execute(
        "UPDATE conversations SET title=?1,title_finalized=1 WHERE id=?2 AND title_finalized=0
         AND NOT EXISTS (SELECT 1 FROM conversation_messages
                         WHERE conversation_id=?2 AND role='assistant' AND turn_id<>?3)",
        params![title, id, turn],
    ).map(|_| ()).map_err(|_| storage_error())
}

#[cfg(test)]
mod native_tests {
    use super::*;

    #[test]
    fn native_titles_wait_for_a_topic_and_never_overwrite_a_manual_or_final_title() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE conversations(id TEXT PRIMARY KEY,title TEXT,title_finalized INTEGER,thread_id TEXT);
             INSERT INTO conversations VALUES('chat','New conversation',0,'original'),
                                             ('manual','New conversation',1,'manual-thread');"
        ).unwrap();
        let title = |id: &str| conn.query_row("SELECT title FROM conversations WHERE id=?1", [id],
            |row| row.get::<_, String>(0)).unwrap();
        for greeting in ["Hi!", "Hello there", "Thanks!", "Good morning", "👋"] {
            assign_native(&conn, "chat", greeting).unwrap();
            assert_eq!(title("chat"), "New conversation");
        }
        let question = "Please compare revenue by city tier.";
        assign_native(&conn, "chat", question).unwrap();
        assert_eq!(title("chat"), "Compare revenue by city tier");
        assert_eq!(native_title(question).unwrap(), title("chat"));
        assert_eq!(native_title("@Sales.csv Compare revenue by city tier").unwrap(), title("chat"));
        conn.execute("UPDATE conversations SET thread_id='replacement' WHERE id='chat'", []).unwrap();
        assign_native(&conn, "chat", "Show sales by item type").unwrap();
        assign_native(&conn, "manual", question).unwrap();
        assert_eq!(title("chat"), "Compare revenue by city tier");
        assert_eq!(title("manual"), "New conversation");
    }
}
