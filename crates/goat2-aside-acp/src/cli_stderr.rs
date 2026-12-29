//! Parser of the text the Aside CLI writes to stderr during a turn (NO_COLOR, without --json).

use std::collections::VecDeque;

use crate::cli::CliStreamEvent;

/// Most bytes kept of one tool's arguments, of its output, and of retained stderr diagnostics.
const MAX_TOOL_TEXT_BYTES: usize = 16 * 1024;

/// Stateful parser for non-JSON `NO_COLOR=1` `aside` CLI `stderr` lines.
#[derive(Default)]
pub struct StderrLineParser {
    block: Block,
    active_tool_id: Option<String>,
    tool_seq: u64,
    diagnostics: DiagnosticTail,
}

/// What a line without a marker of its own continues.
#[derive(Default)]
enum Block {
    #[default]
    None,
    Thinking,
    Error {
        bytes_left: usize,
    },
    Call(OpenCall),
    Output(ToolOutput),
}

/// A tool call whose closing parenthesis has not arrived.
struct OpenCall {
    name: String,
    args: BoundedText,
    /// Open parentheses, the one of the call included.
    depth: i64,
    in_thinking: bool,
}

struct ToolOutput {
    id: String,
    text: BoundedText,
    /// Lines arrived after the last reported result.
    unreported: bool,
}

#[derive(Default)]
struct BoundedText {
    text: String,
    full: bool,
}

impl BoundedText {
    fn push(&mut self, text: &str) {
        if self.full {
            return;
        }
        let room = MAX_TOOL_TEXT_BYTES - self.text.len();
        self.full = text.len() > room;
        self.text.push_str(&text[..text.floor_char_boundary(room)]);
        if self.full {
            self.text.push('…');
        }
    }

    fn push_line(&mut self, line: &str) {
        self.push("\n");
        self.push(line);
    }
}

/// Front-trimmed bounded queue of unmatched non-empty stderr diagnostic lines.
#[derive(Default)]
struct DiagnosticTail {
    lines: VecDeque<String>,
    bytes: usize,
    revision: u64,
}

impl DiagnosticTail {
    fn push_line(&mut self, line: &str) {
        let mut bounded = BoundedText::default();
        bounded.push(line);
        let entry = bounded.text;
        let entry_len = entry.len();
        // Front-trim oldest lines so the most recent failure diagnostics are preserved within budget.
        while !self.lines.is_empty() && self.bytes + entry_len + 1 > MAX_TOOL_TEXT_BYTES {
            if let Some(old) = self.lines.pop_front() {
                self.bytes = self.bytes.saturating_sub(old.len() + 1);
            }
        }
        self.bytes += entry_len + 1;
        self.lines.push_back(entry);
        self.revision = self.revision.saturating_add(1);
    }

    fn text(&self) -> Option<String> {
        if self.lines.is_empty() {
            return None;
        }
        let mut out = String::with_capacity(self.bytes);
        for (idx, line) in self.lines.iter().enumerate() {
            if idx > 0 {
                out.push('\n');
            }
            out.push_str(line);
        }
        Some(out)
    }
}

impl StderrLineParser {
    pub fn feed_line(&mut self, raw_line: &str) -> Vec<CliStreamEvent> {
        let line = raw_line.trim_end_matches(&['\r', '\n'][..]);
        let text = line.trim();
        if text.is_empty() {
            match &mut self.block {
                Block::Call(call) => call.args.push_line(""),
                Block::Output(output) => output.text.push_line(""),
                Block::None | Block::Thinking | Block::Error { .. } => self.block = Block::None,
            }
            return Vec::new();
        }

        // An empty line of output may have lost the space after its mark.
        if let Some(output) = line.strip_prefix(" > ").or((line == " >").then_some("")) {
            return self.output_line(output);
        }
        // Inside a tool's text an indented line is part of it, whatever it says.
        let in_tool_text = matches!(self.block, Block::Call(_) | Block::Output(_));
        if (!in_tool_text || !line.starts_with(char::is_whitespace))
            && let Some(events) = self.marker(line, text)
        {
            return events;
        }

        match &mut self.block {
            Block::Call(_) => self.call_line(line),
            Block::Output(output) => {
                output.text.push_line(line);
                output.unreported = true;
                Vec::new()
            }
            Block::Thinking => vec![CliStreamEvent::ThoughtDelta(format!("{line}\n"))],
            Block::Error { bytes_left } => {
                if *bytes_left == 0 {
                    return Vec::new();
                }
                let truncated = text.len() > *bytes_left;
                let cut = text.floor_char_boundary(*bytes_left);
                let mut msg = text[..cut].to_owned();
                if truncated {
                    msg.push('…');
                    *bytes_left = 0;
                } else {
                    *bytes_left = bytes_left.saturating_sub(msg.len() + 1);
                }
                vec![CliStreamEvent::ErrorLine(msg)]
            }
            Block::None => {
                self.diagnostics.push_line(text);
                Vec::new()
            }
        }
    }

    /// Reports what is still open when stderr ends.
    pub fn finish(&mut self) -> Vec<CliStreamEvent> {
        match std::mem::take(&mut self.block) {
            Block::Call(call) if call.in_thinking => {
                let text = format!("{}({}\n", call.name, call.args.text);
                vec![CliStreamEvent::ThoughtDelta(text)]
            }
            Block::Call(call) => vec![self.start_tool(call.name, &call.args.text, None)],
            Block::Output(output) if output.unreported => vec![CliStreamEvent::ToolResult {
                id: output.id,
                output: output.text.text.trim_end().to_owned(),
            }],
            Block::Output(_) | Block::Thinking | Block::Error { .. } | Block::None => Vec::new(),
        }
    }

    /// Returns the bounded tail of unmatched stderr diagnostic lines observed so far.
    pub fn diagnostics(&self) -> Option<String> {
        self.diagnostics.text()
    }

    /// Monotonically increases each time an unmatched diagnostic line is added.
    pub fn diagnostics_revision(&self) -> u64 {
        self.diagnostics.revision
    }

    /// The events of a line that starts something new.
    fn marker(&mut self, line: &str, text: &str) -> Option<Vec<CliStreamEvent>> {
        let after = |prefix: &str| {
            text.strip_prefix(prefix)
                .map(str::trim)
                .filter(|rest| !rest.is_empty())
                .map(str::to_owned)
        };
        if let Some(id) =
            after("created new session:").or_else(|| after("continuing existing session:"))
        {
            return Some(self.replace_block(Block::None, CliStreamEvent::SessionId(id)));
        }
        if let Some(rest) = line.strip_prefix("Thinking:") {
            let mut events = self.finish();
            self.block = Block::Thinking;
            let thought = rest.trim_start();
            if !thought.is_empty() {
                events.push(CliStreamEvent::ThoughtDelta(format!("{thought}\n")));
            }
            return Some(events);
        }
        if let Some(rest) = strip_error_prefix(
            text,
            matches!(self.block, Block::None | Block::Error { .. }),
        ) {
            let mut events = self.finish();
            let trimmed = rest.strip_prefix(':').unwrap_or(rest).trim();
            if trimmed.is_empty() {
                self.block = Block::Error {
                    bytes_left: MAX_TOOL_TEXT_BYTES,
                };
            } else {
                let mut bounded = BoundedText::default();
                bounded.push(trimmed);
                let used = bounded.text.len();
                self.block = Block::Error {
                    bytes_left: MAX_TOOL_TEXT_BYTES.saturating_sub(used + 1),
                };
                events.push(CliStreamEvent::ErrorLine(bounded.text));
            }
            return Some(events);
        }

        let (name, rest) = split_call(text)?;
        let depth = 1 + parenthesis_balance(rest);
        if let Some((args, id)) = split_call_id(rest)
            // Inside another call, "g(a)) [id]" is the end of that call.
            && !(depth < 0 && matches!(self.block, Block::Call(_)))
        {
            let mut events = self.finish();
            events.push(self.start_tool(name.to_owned(), args, Some(id.to_owned())));
            return Some(events);
        }
        if matches!(self.block, Block::Call(_)) {
            return None;
        }
        if depth <= 0
            && let Some(args) = rest.strip_suffix(')')
        {
            let mut events = self.finish();
            events.push(self.start_tool(name.to_owned(), args, None));
            return Some(events);
        }
        if depth <= 0 {
            return None;
        }
        let in_thinking = matches!(self.block, Block::Thinking);
        let events = self.finish();
        let mut args = BoundedText::default();
        args.push(rest);
        self.block = Block::Call(OpenCall {
            name: name.to_owned(),
            args,
            depth,
            in_thinking,
        });
        Some(events)
    }

    fn replace_block(&mut self, block: Block, event: CliStreamEvent) -> Vec<CliStreamEvent> {
        let mut events = self.finish();
        self.block = block;
        events.push(event);
        events
    }

    fn output_line(&mut self, line: &str) -> Vec<CliStreamEvent> {
        if let Block::Output(output) = &mut self.block {
            output.text.push_line(line);
            output.unreported = true;
            return Vec::new();
        }
        // Output proves that an unfinished call was one, also after a thought.
        if let Block::Call(call) = &mut self.block {
            call.in_thinking = false;
        }
        let mut events = self.finish();
        if let Some(id) = self.active_tool_id.clone() {
            let mut text = BoundedText::default();
            text.push(line);
            events.push(CliStreamEvent::ToolResult {
                id: id.clone(),
                output: text.text.clone(),
            });
            self.block = Block::Output(ToolOutput {
                id,
                text,
                unreported: false,
            });
        }
        events
    }

    /// Adds a line to the open call, which it may end.
    fn call_line(&mut self, line: &str) -> Vec<CliStreamEvent> {
        let Block::Call(call) = &mut self.block else {
            return Vec::new();
        };
        call.depth += parenthesis_balance(line);
        let (rest, id) = match split_call_id(line.trim_end()) {
            Some((rest, id)) => (rest, Some(id.to_owned())),
            None => match line.trim_end().strip_suffix(')') {
                Some(rest) if call.depth <= 0 => (rest, None),
                _ => {
                    call.args.push_line(line);
                    return Vec::new();
                }
            },
        };
        call.args.push_line(rest);
        let (name, args) = (
            std::mem::take(&mut call.name),
            std::mem::take(&mut call.args.text),
        );
        self.block = Block::None;
        vec![self.start_tool(name, &args, id)]
    }

    fn start_tool(&mut self, name: String, args: &str, id: Option<String>) -> CliStreamEvent {
        let id = id.unwrap_or_else(|| {
            self.tool_seq += 1;
            format!("cli-tool-{}", self.tool_seq)
        });
        self.active_tool_id = Some(id.clone());
        let mut preview = BoundedText::default();
        preview.push(args.trim());
        CliStreamEvent::ToolStart {
            id,
            name,
            args_preview: preview.text,
        }
    }
}

/// Strips an error marker prefix (`• Error` / `Error:`, or lowercase `• error` / `error:` outside
/// active thought/tool blocks), returning the rest of the line (which may be empty for a header).
fn strip_error_prefix(text: &str, allow_lowercase: bool) -> Option<&str> {
    if let Some(rest) = text.strip_prefix("• Error")
        && (rest.is_empty() || rest.starts_with([':', ' ', '\t']))
    {
        return Some(rest);
    }
    if let Some(rest) = text.strip_prefix("Error:") {
        return Some(rest);
    }
    if allow_lowercase {
        if let Some(after_bullet) = text.strip_prefix("• ")
            && let Some(head) = after_bullet.get(..5)
            && head.eq_ignore_ascii_case("error")
        {
            let rest = &after_bullet[5..];
            if rest.is_empty() || rest.starts_with([':', ' ', '\t']) {
                return Some(rest);
            }
        }
        if let Some(head) = text.get(..6)
            && head.eq_ignore_ascii_case("error:")
        {
            return Some(&text[6..]);
        }
    }
    None
}

/// "name(rest" of a line that starts like a tool call.
fn split_call(line: &str) -> Option<(&str, &str)> {
    let (name, rest) = line.split_once('(')?;
    let valid = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'));
    valid.then_some((name, rest))
}

/// The text before ") [id]" and the id, when the line ends so.
fn split_call_id(line: &str) -> Option<(&str, &str)> {
    let (args, id) = line.strip_suffix(']')?.rsplit_once(") [")?;
    (!id.is_empty() && !id.contains(char::is_whitespace)).then_some((args, id))
}

/// Open minus closed parentheses, those inside quotes left out. A line whose quotes do not pair up
/// (an apostrophe, a string over several lines) counts all of them.
fn parenthesis_balance(line: &str) -> i64 {
    let (mut all, mut outside) = (0, 0);
    let mut quote = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        let step = match c {
            '(' => 1,
            ')' => -1,
            '\\' if quote.is_some() => {
                chars.next();
                0
            }
            '"' | '\'' | '`' => {
                match quote {
                    None => quote = Some(c),
                    Some(open) if open == c => quote = None,
                    Some(_) => {}
                }
                0
            }
            _ => 0,
        };
        all += step;
        if quote.is_none() {
            outside += step;
        }
    }
    if quote.is_none() { outside } else { all }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(text: &str) -> Vec<CliStreamEvent> {
        let mut parser = StderrLineParser::default();
        let mut events: Vec<_> = text
            .split_inclusive('\n')
            .flat_map(|l| parser.feed_line(l))
            .collect();
        events.extend(parser.finish());
        events
    }

    fn tools(text: &str) -> Vec<(String, String, String, String)> {
        let mut tools: Vec<(String, String, String, String)> = Vec::new();
        for event in feed(text) {
            match event {
                CliStreamEvent::ToolStart {
                    id,
                    name,
                    args_preview,
                } => {
                    tools.push((id, name, args_preview, String::new()));
                }
                CliStreamEvent::ToolResult { id, output } => {
                    tools.iter_mut().find(|t| t.0 == id).expect("started").3 = output;
                }
                _ => {}
            }
        }
        tools
    }

    fn tool(id: &str, name: &str, args: &str, output: &str) -> (String, String, String, String) {
        (id.into(), name.into(), args.into(), output.into())
    }

    #[test]
    fn a_call_and_an_output_over_several_lines_belong_together_without_an_id() {
        let text = concat!(
            "repl(code: const a = f(1)\n\n  console.log(\"(\", a)\n)\n",
            " > first\n >\n > third\nopen(url)\n > ok\n"
        );
        let code = "code: const a = f(1)\n\n  console.log(\"(\", a)";
        assert_eq!(
            tools(text),
            [
                tool("cli-tool-1", "repl", code, "first\n\nthird"),
                tool("cli-tool-2", "open", "url", "ok"),
            ]
        );
    }

    #[test]
    fn a_tool_call_over_several_lines_keeps_all_its_arguments() {
        assert_eq!(
            tools("open(\n  url: 'https://example.com',\n  wait: true\n) [tc_1]\n > opened\n"),
            [tool(
                "tc_1",
                "open",
                "url: 'https://example.com',\n  wait: true",
                "opened"
            )]
        );
        assert_eq!(
            tools("repl(code: const a = f()\n\nconsole.log(a)\ng(a))\n > 1\n"),
            [tool(
                "cli-tool-1",
                "repl",
                "code: const a = f()\n\nconsole.log(a)\ng(a)",
                "1"
            )]
        );
    }

    #[test]
    fn a_parenthesis_inside_a_string_does_not_keep_a_call_open() {
        assert_eq!(
            tools("type(text: ':(')\nopen(url)\n > ok\n"),
            [
                tool("cli-tool-1", "type", "text: ':('", ""),
                tool("cli-tool-2", "open", "url", "ok"),
            ]
        );
    }

    #[test]
    fn tool_output_over_several_lines_is_reported_whole() {
        assert_eq!(
            tools(
                "a(x) [1]\n > first\n   second\n\n   Error: quoted(page)\nplain\nb(y) [2]\n > one\n > two\n"
            ),
            [
                tool(
                    "1",
                    "a",
                    "x",
                    "first\n   second\n\n   Error: quoted(page)\nplain"
                ),
                tool("2", "b", "y", "one\ntwo"),
            ]
        );
    }

    #[test]
    fn an_unfinished_tool_call_neither_hides_later_events_nor_grows_without_bound() {
        let events = feed("type(text: ':('\nThinking: next\nopen(url) [tc_2]\n > ok\n");
        assert!(matches!(&events[0], CliStreamEvent::ToolStart { name, .. } if name == "type"));
        assert!(matches!(&events[1], CliStreamEvent::ThoughtDelta(t) if t == "next\n"));
        assert!(matches!(&events[2], CliStreamEvent::ToolStart { id, .. } if id == "tc_2"));

        let long = "é".repeat(200) + "\n";
        let text = format!(
            "run(\n{}) [tc_3]\n > {}",
            long.repeat(500),
            long.repeat(500)
        );
        let found = tools(&text);
        assert_eq!((found.len(), found[0].0.as_str()), (1, "tc_3"));
        assert!(found[0].2.len() < 20_000 && found[0].3.len() < 20_000);
        let one_line = tools(&format!("run({}) [tc_4]\n", "a".repeat(100_000)));
        assert!(one_line[0].2.len() < 20_000);

        // Prose that looks like the start of a call stays a thought.
        let events = feed("Thinking: compare\nfoo(bar and more\nError: stopped\n");
        assert!(
            matches!(&events[1], CliStreamEvent::ThoughtDelta(t) if t.contains("bar and more"))
        );
        assert!(matches!(&events[2], CliStreamEvent::ErrorLine(_)));
    }

    #[test]
    fn parses_non_json_stderr_session_thinking_and_tools() {
        let mut parser = StderrLineParser::default();
        let ev1 = parser.feed_line("created new session: ses_abc123456789\n");
        assert!(matches!(&ev1[0], CliStreamEvent::SessionId(id) if id == "ses_abc123456789"));

        let ev2 = parser.feed_line("Thinking: checking inbox\n");
        assert!(matches!(&ev2[0], CliStreamEvent::ThoughtDelta(t) if t.contains("checking inbox")));

        let ev3 = parser.feed_line("browser_open(url: 'https://example.com') [tc_1]\n");
        assert!(matches!(
            &ev3[0],
            CliStreamEvent::ToolStart { id, name, .. } if id == "tc_1" && name == "browser_open"
        ));

        let ev4 = parser.feed_line(" > opened tab\n");
        assert!(matches!(
            &ev4[0],
            CliStreamEvent::ToolResult { id, output } if id == "tc_1" && output == "opened tab"
        ));
    }

    #[test]
    fn preserves_plain_diagnostics_multiline_errors_and_caps_memory() {
        let mut parser = StderrLineParser::default();
        assert!(
            parser
                .feed_line("Aside isn't running. Open Aside and sign in first.\n")
                .is_empty()
        );
        assert_eq!(
            parser.diagnostics().as_deref(),
            Some("Aside isn't running. Open Aside and sign in first.")
        );

        let events = feed("• Error\n  401 Unauthorized\n  token expired\n");
        assert_eq!(events.len(), 2);
        assert!(matches!(&events[0], CliStreamEvent::ErrorLine(s) if s == "401 Unauthorized"));
        assert!(matches!(&events[1], CliStreamEvent::ErrorLine(s) if s == "token expired"));

        let events = feed("error: unknown option '--speed'\n");
        assert_eq!(events.len(), 1);
        assert!(matches!(
            &events[0],
            CliStreamEvent::ErrorLine(s) if s == "unknown option '--speed'"
        ));

        // Lowercase "error:" inside Thinking stays thought text.
        let events = feed("Thinking: plan\nerror: retry logic\n");
        assert!(matches!(
            &events[1],
            CliStreamEvent::ThoughtDelta(t) if t == "error: retry logic\n"
        ));

        // Unbounded diagnostic spam is front-trimmed to stay within MAX_TOOL_TEXT_BYTES.
        let mut spam = StderrLineParser::default();
        for i in 0..1000 {
            spam.feed_line(&format!("diagnostic line {i:04}: {}\n", "x".repeat(80)));
        }
        let tail = spam.diagnostics().expect("tail kept");
        assert!(tail.len() <= MAX_TOOL_TEXT_BYTES + 16);
        assert!(tail.contains("diagnostic line 0999"), "kept newest tail");
        assert!(!tail.contains("diagnostic line 0000"), "trimmed oldest");
    }
}
