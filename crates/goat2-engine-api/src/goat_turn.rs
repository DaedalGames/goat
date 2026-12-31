//! The id that names one running turn to an agent whose GOAT MCP server does not know the thread (Aside).
//!
//! GOAT puts it into the messages of the turn and the agent sends it back as the `goatTurn` argument of each GOAT tool
//! call. It only says which turn calls. What the caller may do depends on its own token.

use std::borrow::Cow;

use serde_json::Value;

/// The tool argument, and the key in `_meta` of `session/prompt`.
pub const GOAT_TURN_KEY: &str = "goatTurn";
/// What every id starts with, so one can be found in text.
pub const GOAT_TURN_PREFIX: &str = "goat-turn-";
/// The hex digits after the prefix.
pub const GOAT_TURN_DIGITS: usize = 32;

pub fn new_goat_turn() -> String {
    format!("{GOAT_TURN_PREFIX}{}", uuid::Uuid::new_v4().simple())
}

pub fn is_goat_turn(text: &str) -> bool {
    text.strip_prefix(GOAT_TURN_PREFIX).is_some_and(|digits| {
        digits.len() == GOAT_TURN_DIGITS && digits.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

/// Stands where an id was.
pub const GOAT_TURN_REMOVED: &str = "[goatTurn]";
const GOAT_TURN_LEN: usize = GOAT_TURN_PREFIX.len() + GOAT_TURN_DIGITS;

/// Where the first id in text starts. Any id counts, also one of another host or of a turn that ended.
fn find_goat_turn(text: &[u8]) -> Option<usize> {
    let mut whole = text.windows(GOAT_TURN_LEN);
    whole.position(|part| {
        part.strip_prefix(GOAT_TURN_PREFIX.as_bytes())
            .is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit))
    })
}

/// text with [GOAT_TURN_REMOVED] for each id. Everything else stays as it is.
pub fn without_goat_turns(text: &str) -> Cow<'_, str> {
    let mut rest = text;
    let mut clean = String::new();
    while let Some(at) = find_goat_turn(rest.as_bytes()) {
        clean.push_str(&rest[..at]);
        clean.push_str(GOAT_TURN_REMOVED);
        rest = &rest[at + GOAT_TURN_LEN..];
    }
    if clean.is_empty() {
        return Cow::Borrowed(text);
    }
    Cow::Owned(clean + rest)
}

/// Takes the ids out of every text and key of value. True when there was one.
pub fn remove_goat_turns(value: &mut Value) -> bool {
    match value {
        Value::String(text) => match without_goat_turns(text) {
            Cow::Borrowed(_) => false,
            Cow::Owned(clean) => {
                *text = clean;
                true
            }
        },
        Value::Array(items) => items
            .iter_mut()
            .fold(false, |found, item| remove_goat_turns(item) | found),
        Value::Object(fields) => {
            let named = fields
                .keys()
                .any(|key| find_goat_turn(key.as_bytes()).is_some());
            if named {
                let old = std::mem::take(fields).into_iter();
                *fields = old
                    .map(|(key, value)| (without_goat_turns(&key).into_owned(), value))
                    .collect();
            }
            fields
                .values_mut()
                .fold(named, |found, field| remove_goat_turns(field) | found)
        }
        _ => false,
    }
}

/// Looks for an id in bytes that arrive in pieces.
#[derive(Default)]
pub struct GoatTurnScan {
    /// The end of what was read, where an id may have begun.
    end: Vec<u8>,
    found: bool,
}

impl GoatTurnScan {
    pub fn read(&mut self, piece: &[u8]) {
        if self.found {
            return;
        }
        self.end.extend_from_slice(piece);
        self.found = find_goat_turn(&self.end).is_some();
        let old = self.end.len().saturating_sub(GOAT_TURN_LEN - 1);
        self.end.drain(..old);
    }

    pub fn found(&self) -> bool {
        self.found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_id_is_new_and_has_the_format() {
        let (one, two) = (new_goat_turn(), new_goat_turn());
        assert_ne!(one, two);
        assert!(is_goat_turn(&one) && is_goat_turn(&two));
        for wrong in ["", "goat-turn-", &one[1..], &one[..one.len() - 1]] {
            assert!(!is_goat_turn(wrong), "{wrong}");
        }
        assert!(!is_goat_turn(&format!("{one}0")));
    }

    #[test]
    fn ids_are_taken_out_of_text_values_and_pieces() {
        let id = new_goat_turn();
        let same = format!("goat-turn-1 goat-turn-{} 한글 goat-turn-", "g".repeat(32));
        assert!(matches!(without_goat_turns(&same), Cow::Borrowed(text) if text == same));
        let text = format!("한{id}0 {id}{same}");
        assert_eq!(
            without_goat_turns(&text),
            format!("한[goatTurn]0 [goatTurn]{same}")
        );
        let mut value = serde_json::json!({ &id: [{ "a": text }, 1], "goatTurn": id, "b": same });
        assert!(remove_goat_turns(&mut value));
        assert!(!value.to_string().contains(&id) && value["b"] == same);
        assert!(!remove_goat_turns(&mut value));
        let found = |text: &str, size| {
            let mut scan = GoatTurnScan::default();
            (text.as_bytes().chunks(size)).for_each(|piece| scan.read(piece));
            scan.found()
        };
        for size in 1..text.len() {
            assert!(found(&text, size) && !found(&same, size), "{size}");
        }
    }
}
