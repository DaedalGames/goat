//! Arguments of a tool call as the Aside CLI prints them: "key: value" pairs of JavaScript literals.

use serde_json::{Map, Value, json};

use crate::cli_batch::{BoundedText, MAX_ARGUMENT_BYTES};

const MAX_DEPTH: usize = 32;

/// The arguments between the parentheses of a call, or None when the text is anything else.
pub(crate) fn parse(text: &str) -> Option<Map<String, Value>> {
    Reader { rest: text }.fields(None, 0)
}

struct Reader<'a> {
    rest: &'a str,
}

impl<'a> Reader<'a> {
    fn eat(&mut self, token: &str) -> bool {
        self.rest = self.rest.trim_start();
        let rest = self.rest.strip_prefix(token);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn at_end(&mut self, close: Option<&str>) -> bool {
        match close {
            Some(close) => self.eat(close),
            None => self.rest.trim().is_empty(),
        }
    }

    fn fields(&mut self, close: Option<&str>, depth: usize) -> Option<Map<String, Value>> {
        let mut fields = Map::new();
        while !self.at_end(close) {
            if !fields.is_empty() && !self.eat(",") {
                return None;
            }
            self.rest = self.rest.trim_start();
            let key = match self.quoted()? {
                Some(key) => key,
                None => self
                    .word(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))?
                    .to_owned(),
            };
            if !self.eat(":") {
                return None;
            }
            let value = self.value(depth + 1)?;
            fields.insert(key, value);
        }
        Some(fields)
    }

    fn items(&mut self, depth: usize) -> Option<Vec<Value>> {
        let mut items = Vec::new();
        while !self.eat("]") {
            if !items.is_empty() && !self.eat(",") {
                return None;
            }
            items.push(match self.left_out("item") {
                Some(note) => Value::String(note),
                None => self.value(depth + 1)?,
            });
        }
        Some(items)
    }

    fn value(&mut self, depth: usize) -> Option<Value> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.rest = self.rest.trim_start();
        if let Some(mut text) = self.quoted()? {
            // A long string is printed as several, joined with "+".
            while self.eat("+") {
                self.rest = self.rest.trim_start();
                text.push_str(&self.quoted()??);
            }
            if let Some(note) = self.left_out("character") {
                text.push_str(&note);
            }
            return Some(Value::String(text));
        }
        for cut in ["[Object]", "[Array]"] {
            if self.eat(cut) {
                return Some(Value::String(cut.to_owned()));
            }
        }
        if self.eat("{") {
            return self.fields(Some("}"), depth).map(Value::Object);
        }
        if self.eat("[") {
            return self.items(depth).map(Value::Array);
        }
        match self.word(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '+' | '.'))? {
            "undefined" | "null" => Some(Value::Null),
            "true" => Some(Value::Bool(true)),
            "false" => Some(Value::Bool(false)),
            number => serde_json::from_str(number).ok().map(Value::Number),
        }
    }

    fn word(&mut self, part: impl Fn(char) -> bool) -> Option<&'a str> {
        let end = self.rest.find(|c| !part(c)).unwrap_or(self.rest.len());
        let (word, rest) = self.rest.split_at(end);
        self.rest = rest;
        (!word.is_empty()).then_some(word)
    }

    /// "... 3 more items", which stands for what the CLI did not print.
    fn left_out(&mut self, unit: &str) -> Option<String> {
        let (count, rest) = self
            .rest
            .trim_start()
            .strip_prefix("... ")?
            .split_once(" more ")?;
        let rest = rest.strip_prefix(unit)?;
        let count: u64 = count.parse().ok()?;
        self.rest = rest.strip_prefix('s').unwrap_or(rest);
        Some(format!("… {count} more {unit}s"))
    }

    /// Some(None) when no string starts here, None when one is broken.
    fn quoted(&mut self) -> Option<Option<String>> {
        let mut chars = self.rest.chars();
        let Some(quote) = chars.next().filter(|c| matches!(c, '\'' | '"' | '\x60')) else {
            return Some(None);
        };
        let mut text = String::new();
        loop {
            match chars.next()? {
                c if c == quote => break,
                '\n' => return None,
                '\\' => text.push(match chars.next()? {
                    'n' => '\n',
                    't' => '\t',
                    'r' => '\r',
                    'b' => '\u{8}',
                    'f' => '\u{c}',
                    'v' => '\u{b}',
                    'x' => code(&mut chars, 2)?,
                    'u' => code(&mut chars, 4)?,
                    other => other,
                }),
                c => text.push(c),
            }
        }
        self.rest = chars.as_str();
        Some(Some(text))
    }
}

fn code(chars: &mut std::str::Chars<'_>, digits: usize) -> Option<char> {
    let hex = chars.as_str().get(..digits)?;
    let code = u32::from_str_radix(hex, 16).ok()?;
    chars.nth(digits - 1);
    Some(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER))
}

/// The fields with long texts cut. None when another value is as long.
pub(crate) fn bounded(fields: Map<String, Value>) -> Option<Map<String, Value>> {
    let bounded = fields.into_iter().map(|(key, value)| match value {
        Value::String(text) => {
            let text = BoundedText::arguments(&without_data(&text));
            Some((key, Value::String(text)))
        }
        value => (value.to_string().len() <= MAX_ARGUMENT_BYTES).then_some((key, value)),
    });
    bounded.collect()
}

/// The text with the long data of each data URL replaced by its size.
pub(crate) fn without_data(text: &str) -> String {
    const START: &str = ";base64,";
    let mut parts = text.split(START);
    let mut short = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let is_data = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '/');
        let end = part.find(|c| !is_data(c)).unwrap_or(part.len());
        short += START;
        if end < 64 {
            short += part;
            continue;
        }
        short += &format!("... ({} bytes)", end * 3 / 4);
        short += part[end..].trim_start_matches('=');
    }
    short
}

/// What the row of a call is called: the title the agent gave it, else the name of the tool. A command shows itself.
/// A title that could pass for the name of a GOAT tool is not used.
pub(crate) fn row_title(name: &str, fields: Option<&Map<String, Value>>) -> String {
    let text = |key: &str| {
        let text = fields?.get(key)?.as_str()?.lines().next()?.trim();
        (!text.is_empty()).then(|| text.chars().take(120).collect::<String>())
    };
    let plain = match name {
        _ if name.starts_with("mcp__") => return name.to_owned(),
        "search_tools" => "Searched tools",
        _ => name,
    };
    let title = match name {
        "bash" | "read_file" => None,
        "search_tools" => text("query").map(|query| format!("{plain}: {query}")),
        _ => text("title"),
    };
    let is_safe = |title: &String| {
        let title = title.to_ascii_lowercase();
        let names = ["mcp", ".run", "goat_", "goat.", "goat/", "goat:", "goat-"];
        !names.iter().any(|name| title.contains(name))
    };
    title.filter(is_safe).unwrap_or_else(|| plain.to_owned())
}

/// The kind and the input of a call, in the fields other agents use. A call to an MCP server names the server and
/// the tool, so that arguments which look like those of a GOAT tool do not make it one.
pub(crate) fn tool_input(
    name: &str,
    printed: &str,
    fields: Option<&Map<String, Value>>,
) -> (&'static str, Value) {
    let input = match fields {
        Some(fields) => json!(fields),
        None if printed.is_empty() => json!({}),
        None => json!({ "args": printed }),
    };
    if let Some((server, tool)) = name
        .strip_prefix("mcp__")
        .and_then(|name| name.split_once("__"))
    {
        let input = json!({ "ServerName": server, "ToolName": tool, "Arguments": input });
        return ("other", input);
    }
    let kind = match name {
        "bash" => "execute",
        "write_file" | "edit_file" => "edit",
        "websearch" => "search",
        "webfetch" => "fetch",
        _ => "other",
    };
    (kind, input)
}
