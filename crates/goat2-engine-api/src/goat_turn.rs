//! The id that names one running turn to an agent whose GOAT MCP server does not know the thread (Aside).
//!
//! GOAT puts it into the messages of the turn and the agent sends it back as the `goatTurn` argument of each GOAT tool
//! call. It only says which turn calls. What the caller may do depends on its own token.

use std::borrow::Cow;
use std::sync::{PoisonError, RwLock};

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

/// The digits of the ids of the turns that run on this host.
static RUNNING: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// The id of a turn that runs until this is dropped. Meanwhile its digits are found in any spelling.
#[derive(Debug)]
pub struct RunningGoatTurn(String);

impl RunningGoatTurn {
    pub fn begin() -> Self {
        let id = new_goat_turn();
        let mut running = RUNNING.write().unwrap_or_else(PoisonError::into_inner);
        running.push(id[GOAT_TURN_PREFIX.len()..].to_owned());
        Self(id)
    }

    pub fn id(&self) -> &str {
        &self.0
    }
}

impl Drop for RunningGoatTurn {
    fn drop(&mut self) {
        let mut running = RUNNING.write().unwrap_or_else(PoisonError::into_inner);
        running.retain(|digits| !self.0.ends_with(digits));
    }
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
    replace_in_text(text, &|_| GOAT_TURN_REMOVED.to_owned())
}

fn replace_in_text<'a>(text: &'a str, stand_in: &dyn Fn(&str) -> String) -> Cow<'a, str> {
    let clean = replace_whole(text, stand_in);
    match replace_running(&clean, stand_in) {
        Some(clean) => Cow::Owned(clean),
        None => clean,
    }
}

/// The letters and digits of a text in lower case. Digits of an id can have other characters between them.
fn letters(text: &[u8]) -> String {
    let letters = text.iter().filter(|byte| byte.is_ascii_alphanumeric());
    letters
        .map(|byte| char::from(byte.to_ascii_lowercase()))
        .collect()
}

/// Replaces the digits of running turns, however they are written.
fn replace_running(text: &str, stand_in: &dyn Fn(&str) -> String) -> Option<String> {
    let running = RUNNING.read().unwrap_or_else(PoisonError::into_inner);
    if running.is_empty() || text.len() < GOAT_TURN_DIGITS {
        return None;
    }
    let letters = letters(text.as_bytes());
    let mut found: Vec<(usize, &str)> = (running.iter())
        .flat_map(|digits| letters.match_indices(digits.as_str()))
        .collect();
    if found.is_empty() {
        return None;
    }
    found.sort_unstable();
    let bytes = text.bytes().enumerate();
    let places: Vec<usize> = bytes
        .filter_map(|(at, byte)| byte.is_ascii_alphanumeric().then_some(at))
        .collect();
    let (mut clean, mut kept) = (String::new(), 0);
    for (start, digits) in found {
        let prefix = "goatturn";
        let begun = letters[..start].ends_with(prefix);
        let from = places[if begun { start - prefix.len() } else { start }];
        clean.push_str(&text[kept..from.max(kept)]);
        clean.push_str(&stand_in(&format!("{GOAT_TURN_PREFIX}{digits}")));
        kept = places[start + GOAT_TURN_DIGITS - 1] + 1;
    }
    Some(clean + &text[kept..])
}

fn replace_whole<'a>(text: &'a str, stand_in: &dyn Fn(&str) -> String) -> Cow<'a, str> {
    let mut rest = text;
    let mut clean = String::new();
    while let Some(at) = find_goat_turn(rest.as_bytes()) {
        clean.push_str(&rest[..at]);
        clean.push_str(&stand_in(&rest[at..at + GOAT_TURN_LEN].to_lowercase()));
        rest = &rest[at + GOAT_TURN_LEN..];
    }
    if clean.is_empty() {
        return Cow::Borrowed(text);
    }
    Cow::Owned(clean + rest)
}

/// Takes the ids out of every text and key of value. True when there was one.
pub fn remove_goat_turns(value: &mut Value) -> bool {
    replace_goat_turns(value, &|_| GOAT_TURN_REMOVED.to_owned())
}

/// [remove_goat_turns] with what stands for each id. Where texts are compared, two ids need two different ones.
pub fn replace_goat_turns(value: &mut Value, stand_in: &dyn Fn(&str) -> String) -> bool {
    match value {
        Value::String(text) => match replace_in_text(text, stand_in) {
            Cow::Borrowed(_) => false,
            Cow::Owned(clean) => {
                *text = clean;
                true
            }
        },
        Value::Array(items) => items.iter_mut().fold(false, |found, item| {
            replace_goat_turns(item, stand_in) | found
        }),
        Value::Object(fields) => {
            let is_clean =
                |key: &String| matches!(replace_in_text(key, stand_in), Cow::Borrowed(_));
            let named = !fields.keys().all(is_clean);
            if named {
                for (key, value) in std::mem::take(fields) {
                    let clean = replace_in_text(&key, stand_in).into_owned();
                    // Two names can become the same one, and both values stay.
                    let mut free = clean.clone();
                    for number in 2.. {
                        if !fields.contains_key(&free) {
                            break;
                        }
                        free = format!("{clean} ({number})");
                    }
                    fields.insert(free, value);
                }
            }
            fields.values_mut().fold(named, |found, field| {
                replace_goat_turns(field, stand_in) | found
            })
        }
        _ => false,
    }
}

/// Looks for an id in bytes that arrive in pieces.
#[derive(Default)]
pub struct GoatTurnScan {
    /// The end of what was read, where an id may have begun.
    end: Vec<u8>,
    /// The same for the digits of a running turn.
    letters: String,
    found: bool,
}

impl GoatTurnScan {
    pub fn read(&mut self, piece: &[u8]) {
        if self.found {
            return;
        }
        self.end.extend_from_slice(piece);
        self.letters += &letters(piece);
        let running = RUNNING.read().unwrap_or_else(PoisonError::into_inner);
        self.found = find_goat_turn(&self.end).is_some()
            || (running.iter()).any(|digits| self.letters.contains(digits));
        let old = self.letters.len().saturating_sub(GOAT_TURN_DIGITS - 1);
        self.letters.drain(..old);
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
        let mut names = serde_json::json!({ &id: 1, new_goat_turn(): 2 });
        remove_goat_turns(&mut names);
        assert_eq!(names.as_object().unwrap().len(), 2, "{names}");
        let found = |text: &str, size| {
            let mut scan = GoatTurnScan::default();
            (text.as_bytes().chunks(size)).for_each(|piece| scan.read(piece));
            scan.found()
        };
        for size in 1..text.len() {
            assert!(found(&text, size) && !found(&same, size), "{size}");
        }
        // The digits of a running turn alone, in any spelling.
        let turn = RunningGoatTurn::begin();
        let digits = &turn.id()[GOAT_TURN_PREFIX.len()..];
        let (one, two) = digits.split_at(9);
        let spelled = [
            format!("a {digits}."),
            format!("a GOAT-Turn\u{2011}{}.", digits.to_uppercase()),
            format!("a {one}-**{two}."),
            format!("a {one}\n {two}."),
        ];
        for text in &spelled {
            assert_eq!(without_goat_turns(text), "a [goatTurn].", "{text}");
            assert!(found(text, 7));
        }
        drop(turn);
        assert_eq!(without_goat_turns(&spelled[0]), spelled[0]);
    }
}
