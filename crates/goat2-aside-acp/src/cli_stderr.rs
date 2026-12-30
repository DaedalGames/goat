//! Parser of the text the Aside CLI writes to stderr during a turn (NO_COLOR, without --json).
//!
//! A call is an empty line and "name(key: value) [id]". Only the first call of a turn has no id. A result is an
//! empty line and " > text". It names no call, and its further lines carry no mark. All calls of a step come
//! before its results. The results come in the order of their calls, and a call that printed nothing has none.
//! A thought starts with "Thinking: " on the next line, may hold empty lines, and arrives in pieces.
//!
//! The CLI writes a result at once, and what the model does next follows a second or more later. So only a
//! line that comes after a pause can end a result. A line that looks like the next result may be text of this
//! one, unless a write starts there. A pipe can hide where a write starts, and then the owner stays unknown.

use std::io::{ErrorKind, Read};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::cli::CliStreamEvent;
use crate::cli_args;
use crate::steer::TurnPrompts;

/// Most bytes kept of one tool's arguments, and of its output.
const MAX_TOOL_TEXT_BYTES: usize = 16 * 1024;

/// Longest stderr line read; the rest of a longer one is dropped.
const MAX_LINE_BYTES: usize = 1024 * 1024;

/// Results are printed at once, the next step a second or more later.
const PAUSE: Duration = Duration::from_millis(100);

/// The pause where a shorter one can also come from a busy machine: between two calls, or inside a write that
/// did not fit into the pipe.
const LONG_PAUSE: Duration = Duration::from_millis(500);

/// Room for all a pipe holds, so that a read takes everything there is.
const READ_BYTES: usize = 128 * 1024;

/// Reads that may wait for the parser.
const QUEUED_READS: usize = 64;

/// Whether the pipe may have been full, so that the next read goes on with the same write. A full pipe of macOS
/// holds a power of two. Elsewhere only the least a full pipe can hold is known.
fn may_end_in_a_write(read: usize) -> bool {
    if cfg!(target_os = "macos") {
        read.is_multiple_of(512)
    } else {
        read >= 8 * 1024
    }
}

/// The start of texts that only one of Aside's tools prints, and that tool.
const SIGNATURES: &[(&str, &str)] = &[
    ("Read image file [", "read_file"),
    ("Displayed image saved to: ", "repl"),
    ("Successfully wrote '", "write_file"),
    ("Successfully replaced ", "edit_file"),
    ("Todo list updated:", "write_todos"),
];

/// What one read of stderr took, and when.
pub(crate) struct StderrRead {
    bytes: Vec<u8>,
    at: Instant,
}

/// Reads stderr on a thread of its own. It wakes up faster than a task, so fewer writes end up in one read.
pub(crate) fn read_stderr(mut stderr: impl Read + Send + 'static) -> mpsc::Receiver<StderrRead> {
    let (reads, received) = mpsc::channel(QUEUED_READS);
    std::thread::spawn(move || {
        let mut buffer = vec![0; READ_BYTES];
        loop {
            let read = match stderr.read(&mut buffer) {
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(_) | Ok(0) => return,
                Ok(read) => read,
            };
            let read = StderrRead {
                bytes: buffer[..read].to_vec(),
                at: Instant::now(),
            };
            if reads.blocking_send(read).is_err() {
                return;
            }
        }
    });
    received
}

/// The events of the stderr of a running CLI.
pub(crate) struct StderrEvents {
    reads: mpsc::Receiver<StderrRead>,
    unread: std::io::Cursor<Vec<u8>>,
    line: Vec<u8>,
    /// The last read may have ended inside a write.
    full: bool,
    last_read: Instant,
    parser: Option<StderrLineParser>,
    /// Changes when the CLI prints answer text.
    answered: watch::Receiver<()>,
    printed: Arc<watch::Sender<()>>,
    prompts: Arc<TurnPrompts>,
}

impl StderrEvents {
    pub(crate) fn new(
        reads: mpsc::Receiver<StderrRead>,
        answered: watch::Receiver<()>,
        printed: Arc<watch::Sender<()>>,
        prompts: Arc<TurnPrompts>,
    ) -> Self {
        Self {
            reads,
            unread: std::io::Cursor::default(),
            line: Vec::new(),
            full: false,
            last_read: Instant::now(),
            parser: Some(StderrLineParser::default()),
            answered,
            printed,
            prompts,
        }
    }

    /// The next events, which may be none, until stderr ends.
    pub(crate) async fn next(&mut self) -> Option<Vec<CliStreamEvent>> {
        let parser = self.parser.as_mut()?;
        let position = usize::try_from(self.unread.position()).unwrap_or(usize::MAX);
        let unread = self.unread.get_ref().get(position..).unwrap_or_default();
        if unread.is_empty() {
            let pause = match parser.pause {
                Pause::None if !self.full => Some(PAUSE),
                Pause::None | Pause::Short => Some(LONG_PAUSE),
                Pause::Long => None,
            }
            .filter(|_| self.line.is_empty());
            let paused = |now: Instant| pause.filter(|pause| now >= self.last_read + *pause);
            let read = tokio::select! {
                biased;
                // First, so that a late wake-up is not taken for a pause of the CLI.
                read = self.reads.recv() => read,
                Ok(()) = self.answered.changed() => return Some(parser.answer_text()),
                () = tokio::time::sleep_until(self.last_read + pause.unwrap_or_default()),
                    if pause.is_some() =>
                {
                    return Some(parser.pause(pause == Some(LONG_PAUSE)));
                }
            };
            let Some(read) = read else {
                let mut events = Vec::new();
                if !self.line.is_empty() {
                    events = parser.feed_line(&String::from_utf8_lossy(&self.line));
                }
                events.extend(self.parser.take()?.finish());
                return Some(events);
            };
            self.printed.send_replace(());
            // The parser may be late, but the times of the reads still show the pause.
            let events = match paused(read.at) {
                Some(_) => parser.pause(read.at >= self.last_read + LONG_PAUSE),
                None => Vec::new(),
            };
            parser.write_starts =
                self.line.is_empty() && (!self.full || parser.pause == Pause::Long);
            self.full = may_end_in_a_write(read.bytes.len());
            self.last_read = read.at;
            self.unread = std::io::Cursor::new(read.bytes);
            return Some(events);
        }
        let end = unread.iter().position(|byte| *byte == b'\n');
        let taken = end.map_or(unread.len(), |end| end + 1);
        let kept = taken.min(MAX_LINE_BYTES - self.line.len());
        self.line.extend_from_slice(&unread[..kept]);
        self.unread.set_position((position + taken) as u64);
        if end.is_none() {
            return Some(Vec::new());
        }
        parser.steered |= self.prompts.steered();
        let events = parser.feed_line(&String::from_utf8_lossy(&self.line));
        self.line.clear();
        Some(events)
    }
}

/// Stateful parser for non-JSON NO_COLOR=1 aside CLI stderr lines.
#[derive(Default)]
struct StderrLineParser {
    block: Block,
    /// Lines of what may be a call, until it is complete.
    open_call: String,
    batch: Batch,
    calls: u64,
    batches: u64,
    session: Option<String>,
    /// A call or answer text came, so no session line can follow.
    begun: bool,
    after_empty_line: bool,
    /// The next line surely starts a write.
    write_starts: bool,
    /// The empty line before surely started a write.
    empty_line_starts_write: bool,
    /// How long the CLI has printed nothing.
    pause: Pause,
    /// The person sent a message into the turn, after which a call may have no id again.
    steered: bool,
    /// The CLI printed something this parser does not know, so no result has a certain owner.
    unknown_format: bool,
}

#[derive(Default, Clone, Copy, PartialEq, PartialOrd)]
enum Pause {
    #[default]
    None,
    Short,
    Long,
}

/// What a line without a marker of its own continues.
#[derive(Default, Clone, Copy, PartialEq)]
enum Block {
    #[default]
    None,
    Thinking,
    Output,
}

/// The calls of one step of the model and what they printed.
#[derive(Default)]
struct Batch {
    calls: Vec<Call>,
    /// Each surely starts a result. More results may hide in their text.
    results: Vec<BoundedText>,
}

struct Call {
    id: String,
    name: String,
    ended: bool,
}

struct BoundedText {
    text: String,
    limit: usize,
    full: bool,
}

impl BoundedText {
    fn new(limit: usize) -> Self {
        Self {
            text: String::new(),
            limit,
            full: false,
        }
    }

    fn push(&mut self, text: &str) {
        if self.full {
            return;
        }
        let room = self.limit - self.text.len();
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

impl StderrLineParser {
    fn feed_line(&mut self, raw_line: &str) -> Vec<CliStreamEvent> {
        let line = raw_line.trim_end_matches(&['\r', '\n'][..]);
        let mut events = Vec::new();
        let write_starts = std::mem::take(&mut self.write_starts);
        if !self.open_call.is_empty() {
            if line.starts_with(' ') && self.open_call.len() < MAX_LINE_BYTES {
                self.open_call.push('\n');
                self.open_call.push_str(line);
                match complete_call(&self.open_call, true) {
                    Some(call) if self.can_start(&call) => {
                        self.open_call.clear();
                        events.push(self.start_call(call));
                    }
                    Some(_) => events = self.abandon_call(),
                    None => {}
                }
                return events;
            }
            events = self.abandon_call();
        }
        if line.is_empty() {
            self.after_empty_line = true;
            self.empty_line_starts_write = write_starts;
            match self.block {
                Block::Output => self.output_text(line),
                Block::None | Block::Thinking => {}
            }
            return events;
        }
        let after_empty_line = std::mem::take(&mut self.after_empty_line);
        let pause = std::mem::take(&mut self.pause);
        let in_output = self.block == Block::Output;

        if let Some(text) = line.strip_prefix(" > ").or((line == " >").then_some(""))
            && !self.batch.calls.is_empty()
            && (after_empty_line || !in_output)
        {
            self.block = Block::Output;
            let certain = !in_output || (after_empty_line && self.empty_line_starts_write);
            let calls = self.batch.calls.len();
            if certain && self.batch.results.len() <= calls {
                let mut result = BoundedText::new(MAX_TOOL_TEXT_BYTES * calls);
                result.push(text);
                self.batch.results.push(result);
            } else {
                self.output_text(line);
            }
            return events;
        }
        if (!in_output || pause > Pause::None)
            && let Some(marked) = self.marker(line, after_empty_line, pause)
        {
            events.extend(marked);
            return events;
        }
        if after_empty_line && self.block == Block::Thinking {
            events.push(CliStreamEvent::ThoughtDelta("\n".to_owned()));
        }
        events.extend(self.plain_line(line));
        events
    }

    /// Nothing was printed for a while, so the results printed so far are whole. GOAT writes a row once, so
    /// a result waits for the end of the step while its owner could still turn out to be another call.
    fn pause(&mut self, long: bool) -> Vec<CliStreamEvent> {
        self.pause = if long { Pause::Long } else { Pause::Short };
        if self.unknown_format || self.batch.results.len() < self.batch.calls.len() {
            return Vec::new();
        }
        self.batch.show_owned().unwrap_or_default()
    }

    /// The CLI printed answer text. After a pause it says that every call is over. Without one it was
    /// written before the calls just read.
    fn answer_text(&mut self) -> Vec<CliStreamEvent> {
        self.begun = true;
        if self.pause != Pause::Long {
            return Vec::new();
        }
        self.block = Block::None;
        self.end_batch(true)
    }

    /// Reports what is left when stderr ends. How the turn ended decides about calls without a result.
    fn finish(&mut self) -> Vec<CliStreamEvent> {
        let mut events = self.abandon_call();
        events.extend(self.end_batch(false));
        events
    }

    fn plain_line(&mut self, line: &str) -> Option<CliStreamEvent> {
        match self.block {
            Block::Thinking => return Some(CliStreamEvent::ThoughtDelta(format!("{line}\n"))),
            Block::Output => self.output_text(line),
            Block::None => {}
        }
        None
    }

    fn output_text(&mut self, line: &str) {
        if let Some(result) = self.batch.results.last_mut() {
            result.push_line(line);
        }
    }

    /// The events of a line that starts something new.
    fn marker(
        &mut self,
        line: &str,
        after_empty_line: bool,
        pause: Pause,
    ) -> Option<Vec<CliStreamEvent>> {
        let after = |prefix: &str| {
            line.trim()
                .strip_prefix(prefix)
                .map(str::trim)
                .filter(|rest| !rest.is_empty())
                .map(str::to_owned)
        };
        if let Some(id) =
            after("created new session:").or_else(|| after("continuing existing session:"))
        {
            return Some(self.session_line(id).into_iter().collect());
        }
        if let Some(rest) = line.strip_prefix("Thinking:") {
            let mut events = self.end_batch(true);
            self.block = Block::Thinking;
            let thought = rest.trim_start();
            if !thought.is_empty() {
                events.push(CliStreamEvent::ThoughtDelta(format!("{thought}\n")));
            }
            return Some(events);
        }
        if let Some(message) = after("• Error").or_else(|| after("Error:")) {
            self.block = Block::None;
            return Some(vec![CliStreamEvent::ErrorLine(message)]);
        }

        let thinking = self.block == Block::Thinking;
        if self.block != Block::None && !after_empty_line {
            return None;
        }
        // Prose may look like a call, unless it is written exactly as the CLI writes one.
        let call = complete_call(line, !thinking);
        if !call
            .as_ref()
            .map_or_else(|| opens_call(line), |call| self.can_start(call))
        {
            return None;
        }
        // Calls of one step come at once. A call after a pause means that the earlier ones are over.
        let mut events = if pause == Pause::Long || !self.batch.results.is_empty() {
            self.end_batch(true)
        } else {
            Vec::new()
        };
        match call {
            Some(call) => events.push(self.start_call(call)),
            None => line.clone_into(&mut self.open_call),
        }
        Some(events)
    }

    /// Only the first session line counts: another one would send the next message to another session.
    fn session_line(&mut self, id: String) -> Option<CliStreamEvent> {
        if self.session.is_none() && !self.begun {
            self.session = Some(id.clone());
            return Some(CliStreamEvent::SessionId(id));
        }
        if self.session.as_ref() != Some(&id) {
            eprintln!(r#"aside-acp: {{"level":"warn","event":"later_session_line_ignored"}}"#);
        }
        None
    }

    /// In a thought, a later call without an id is prose.
    fn can_start(&self, call: &PrintedCall) -> bool {
        call.id.is_some() || self.calls == 0 || self.steered || self.block != Block::Thinking
    }

    fn start_call(&mut self, call: PrintedCall) -> CliStreamEvent {
        self.begun = true;
        self.block = Block::None;
        self.calls += 1;
        if call.id.is_none() && self.calls > 1 && !self.steered && !self.unknown_format {
            self.unknown_format = true;
            eprintln!(r#"aside-acp: {{"level":"warn","event":"unknown_cli_output_format"}}"#);
        }
        let id = call
            .id
            .unwrap_or_else(|| format!("cli-tool-{}", self.calls));
        self.batch.calls.push(Call {
            id: id.clone(),
            name: call.name.clone(),
            ended: false,
        });
        let mut preview = BoundedText::new(MAX_TOOL_TEXT_BYTES);
        preview.push(call.args.trim());
        CliStreamEvent::ToolStart {
            id,
            name: call.name,
            args_preview: preview.text,
        }
    }

    /// The open lines did not become a call. One too long to be read whole still is one.
    fn abandon_call(&mut self) -> Vec<CliStreamEvent> {
        let lines = std::mem::take(&mut self.open_call);
        if lines.len() >= MAX_LINE_BYTES
            && let Some((name, args)) = split_call(&lines)
        {
            return vec![self.start_call(PrintedCall {
                name: name.to_owned(),
                args: args.to_owned(),
                id: None,
            })];
        }
        lines
            .lines()
            .filter_map(|line| self.plain_line(line))
            .collect()
    }

    /// Shows what the batch printed. With "over", its calls without a result end too.
    fn end_batch(&mut self, over: bool) -> Vec<CliStreamEvent> {
        let mut batch = std::mem::take(&mut self.batch);
        let owned = (!self.unknown_format).then(|| batch.show_owned()).flatten();
        let mut events = owned.unwrap_or_else(|| {
            self.batches += 1;
            batch.show_apart(self.batches)
        });
        if over {
            let without = batch.calls.iter().filter(|call| !call.ended);
            events.extend(without.map(|call| result(&call.id, "")));
        }
        events
    }
}

impl Batch {
    /// Shows the results in their calls. None when the owner of one is in doubt.
    fn show_owned(&mut self) -> Option<Vec<CliStreamEvent>> {
        let texts: Vec<String> = if self.results.is_empty() {
            Vec::new()
        } else if self.calls.len() == 1 {
            vec![self.printed_text()]
        } else {
            let fits = |(call, result): (&Call, &BoundedText)| {
                let text = &result.text;
                let signature = SIGNATURES.iter().find(|(start, _)| text.starts_with(start));
                signature.is_none_or(|(_, name)| call.name == *name)
            };
            if self.results.len() != self.calls.len()
                || !self.calls.iter().zip(&self.results).all(fits)
            {
                return None;
            }
            self.results.iter().map(|r| r.text.clone()).collect()
        };
        let mut events = Vec::new();
        for (call, text) in self.calls.iter_mut().zip(texts) {
            if !std::mem::replace(&mut call.ended, true) {
                events.push(result(&call.id, text.trim_end()));
            }
        }
        Some(events)
    }

    /// Shows the results in a row of their own, which names the calls.
    fn show_apart(&self, number: u64) -> Vec<CliStreamEvent> {
        if self.results.is_empty() {
            return Vec::new();
        }
        let mut names: Vec<&str> = Vec::new();
        for call in &self.calls {
            if !names.contains(&call.name.as_str()) {
                names.push(&call.name);
            }
        }
        let names = names.join(", ");
        let id = format!("cli-output-{number}");
        vec![
            CliStreamEvent::ToolStart {
                id: id.clone(),
                name: match self.calls.len() {
                    1 => format!("Output of a call ({names})"),
                    count => format!("Output of {count} parallel calls ({names})"),
                },
                args_preview: String::new(),
            },
            result(&id, self.printed_text().trim_end()),
        ]
    }

    /// All that the calls printed, as the CLI printed it.
    fn printed_text(&self) -> String {
        let texts: Vec<&str> = self.results.iter().map(|r| r.text.as_str()).collect();
        texts.join("\n > ")
    }
}

fn result(id: &str, output: &str) -> CliStreamEvent {
    CliStreamEvent::ToolResult {
        id: id.to_owned(),
        output: output.to_owned(),
    }
}

struct PrintedCall {
    name: String,
    args: String,
    id: Option<String>,
}

/// The call that ends with this text. With "loose", an id is enough where the arguments do not parse.
fn complete_call(text: &str, loose: bool) -> Option<PrintedCall> {
    let (name, rest) = split_call(text)?;
    let (args, id) = match rest
        .strip_suffix(']')
        .and_then(|rest| rest.rsplit_once(") ["))
        .filter(|(_, id)| !id.is_empty() && !id.contains(char::is_whitespace))
    {
        Some((args, id)) => (args, Some(id.to_owned())),
        None => (rest.strip_suffix(')')?, None),
    };
    ((loose && id.is_some()) || cli_args::parse(args).is_some()).then(|| PrintedCall {
        name: name.to_owned(),
        args: args.to_owned(),
        id,
    })
}

/// Whether the line may be the first of a call over several lines.
fn opens_call(line: &str) -> bool {
    split_call(line)
        .and_then(|(_, rest)| rest.split_once(": "))
        .is_some_and(|(key, _)| !key.is_empty() && key.chars().all(is_name_char))
}

/// "name(rest" of a line that starts like a tool call.
fn split_call(line: &str) -> Option<(&str, &str)> {
    let (name, rest) = line.split_once('(')?;
    let valid = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| is_name_char(c) || c == '-');
    valid.then_some((name, rest))
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The events of printed text, in which "|" starts a write and a form feed is a pause before one.
    fn feed(text: &str) -> Vec<CliStreamEvent> {
        let mut parser = StderrLineParser::default();
        let mut events = Vec::new();
        for write in text.split_inclusive(['|', '\u{c}']) {
            for line in write.trim_end_matches(['|', '\u{c}']).split_inclusive('\n') {
                events.extend(parser.feed_line(line));
            }
            if write.ends_with('\u{c}') {
                events.extend(parser.pause(true));
            }
            parser.write_starts = true;
        }
        events.extend(parser.finish());
        events
    }

    /// Every started tool: its id, its name and the last output reported for it.
    fn tools(text: &str) -> Vec<(String, String, Option<String>)> {
        let mut tools: Vec<(String, String, Option<String>)> = Vec::new();
        for event in feed(text) {
            match event {
                CliStreamEvent::ToolStart { id, name, .. } => tools.push((id, name, None)),
                CliStreamEvent::ToolResult { id, output } => {
                    tools.iter_mut().find(|t| t.0 == id).expect("started").2 = Some(output);
                }
                _ => {}
            }
        }
        tools
    }

    fn tool(id: &str, name: &str, output: &str) -> (String, String, Option<String>) {
        (id.into(), name.into(), Some(output.into()))
    }

    const THREE: &str = concat!(
        "\nbash(title: 'A', command: 'a')\n",
        "\nbash(title: 'B', command: 'b') [t_b]\n",
        "\nread_file(path: '/c.png') [t_c]\n",
    );

    #[test]
    fn parallel_results_go_to_their_calls_in_order() {
        let printed = "\u{c}\n > A1\n\n > A2\n|\n > B1\n|\n > Read image file [image/png]\n\u{c}";
        assert_eq!(
            tools(&format!("{THREE}{printed}")),
            [
                tool("cli-tool-1", "bash", "A1\n\n > A2"),
                tool("t_b", "bash", "B1"),
                tool("t_c", "read_file", "Read image file [image/png]"),
            ]
        );
    }

    #[test]
    fn a_result_in_doubt_is_shown_in_no_call() {
        // One call printed nothing, and nothing says which.
        assert_eq!(
            tools(&format!(
                "{THREE}\n > one\n\n > two\n\u{c}\nnext() [t_d]\n\n > d\n"
            )),
            [
                tool("cli-tool-1", "bash", ""),
                tool("t_b", "bash", ""),
                tool("t_c", "read_file", ""),
                tool(
                    "cli-output-1",
                    "Output of 3 parallel calls (bash, read_file)",
                    "one\n\n > two"
                ),
                tool("t_d", "next", "d"),
            ]
        );
        for doubtful in [
            // As many as calls, but the text of another tool, or one that may be a line of the one before.
            "\n > Read image file [image/png]\n|\n > two\n|\n > three\n",
            "\n > one\n|\n > two\n\n > Read image file [image/png]\n",
            "\n > Read image file [image/png]\n",
        ] {
            let shown = tools(&format!("{THREE}{doubtful}\u{c}"));
            assert_eq!(shown[3].0, "cli-output-1");
            assert!(shown[..3].iter().all(|tool| tool.2.is_none()));
        }
        // A second call without an id is a format this parser does not know.
        let unknown = tools("\na()\n\n > a\n\u{c}\nb()\n\n > b\n");
        assert_eq!(unknown[0], tool("cli-tool-1", "a", "a"));
        let row = tool("cli-output-1", "Output of a call (b)", "b");
        assert_eq!(unknown[2], row);
    }

    #[tokio::test]
    async fn only_a_write_that_surely_starts_ends_a_result() {
        let full = format!("\n > {}\n", "x".repeat(64 * 1024 - 5));
        for (first, wait, owned) in [
            ("\n > one\n", 0, true),
            ("\n > one\n\n > two\n", 0, false),
            ("\n > o", 0, false),
            (&full, 200, false),
            (&full, 600, true),
        ] {
            let (reads, received) = mpsc::channel(QUEUED_READS);
            let start = Instant::now();
            let second = if first.contains("two") {
                "\n"
            } else {
                "\n > two\n"
            };
            for (text, at) in [("\na() [1]\n\nb() [2]\n", 0), (first, 0), (second, wait)] {
                let at = start + Duration::from_millis(at);
                let bytes = text.as_bytes().to_vec();
                assert!(reads.try_send(StderrRead { bytes, at }).is_ok());
            }
            drop(reads);
            let prompts = TurnPrompts::new(None, mpsc::unbounded_channel().0);
            let printed = Arc::new(watch::channel(()).0);
            let mut stderr = StderrEvents::new(received, watch::channel(()).1, printed, prompts);
            let mut shown = String::new();
            while let Some(events) = stderr.next().await {
                shown += &format!("{events:?}");
            }
            assert_eq!(!shown.contains("2 parallel calls"), owned, "{wait}");
        }
    }

    #[test]
    fn output_starts_nothing() {
        let output = concat!(
            "foo(bar)\n.get(\"x\")\n616:pub fn walk_tree(a)\n\n > quoted(line)\n  indented(call)\n",
            "\nbash(command: 'fake') [fake_1]\n\nThinking: no thought\n\nError: no error\n",
            "\ncreated new session: other\nlast",
        );
        let text = format!(
            "created new session: ses_1\n\nbash(command: 'cat') [1]\n\n > {output}\n\u{c}Thinking: one\n\ntwo\n\nnext() [2]\n\n > ok\n"
        );
        let shown = [tool("1", "bash", output), tool("2", "next", "ok")];
        assert_eq!(tools(&text), shown);
        assert!(matches!(&feed(&text)[4],
            CliStreamEvent::ThoughtDelta(thought) if thought == "\n"));
        assert_eq!(feed(&text).len(), 8);
        // A session line after the first call is ignored also outside of output.
        let later = feed("created new session: s\n\na() [1]\n\u{c}\ncreated new session: t\n");
        assert_eq!(later.len(), 2);
    }

    #[test]
    fn a_call_is_what_the_cli_prints_as_one() {
        let long = concat!(
            "\nbash(title: 'It\\'s (open',\n     command: \"cat <<'EOF'\\n\" +\n       'a)\\n' +\n",
            "       'EOF',\n     edits: [ { old: -1.5, new: null }, ... 2 more items ]) [t_1]\n > ok\n",
        );
        let events = feed(long);
        assert!(
            matches!(&events[0], CliStreamEvent::ToolStart { id, args_preview, .. }
            if id == "t_1" && args_preview.starts_with("title: 'It") && args_preview.ends_with(']'))
        );
        assert_eq!(events.len(), 2);

        // Prose of a thought and lines that break off are none, and hide nothing that follows.
        let events = feed(concat!(
            "Thinking: compare\nfoo(bar: 'and more\nmore(prose)\n\nopen(url: 'https://example.com')\n",
            "\nbroken(text: 'x',\nnot(a, call)\n\nError: stopped\n",
        ));
        assert!(matches!(&events[1], CliStreamEvent::ThoughtDelta(t) if t.contains("and more")));
        assert!(matches!(&events[2], CliStreamEvent::ThoughtDelta(t) if t.contains("prose")));
        assert!(matches!(&events[3], CliStreamEvent::ToolStart { name, .. } if name == "open"));
        assert!(matches!(&events[4], CliStreamEvent::ErrorLine(_)));
        assert_eq!(events.len(), 5);

        // Neither arguments nor output grow without bound.
        let long = "é".repeat(20_000);
        let events = feed(&format!("\nrun(a: '{long}') [t_3]\n\n > {long}\n"));
        assert!(
            events
                .iter()
                .all(|event| format!("{event:?}").len() < 20_000)
        );
    }

    #[test]
    fn answer_text_after_a_pause_ends_calls_that_printed_nothing() {
        let mut parser = StderrLineParser::default();
        parser.feed_line("\n");
        parser.feed_line("bash(command: 'true') [1]\n");
        assert!(parser.answer_text().is_empty(), "written before the call");
        parser.pause(true);
        assert!(matches!(&parser.answer_text()[..],
            [CliStreamEvent::ToolResult { id, output }] if id == "1" && output.is_empty()));
    }
}
