//! The answers this host gave to the GOAT tool calls of Aside turns, to know those calls in the thread.
//!
//! Aside reaches GOAT through a server of its own settings, so its tool rows carry whatever name that server has
//! there, and another server may have the same. A row is GOAT's only when it shows an answer this host gave to
//! the same tool in the same run ([super::aside_turns]). That changes how the row reads and allows nothing.

use std::collections::VecDeque;

use goat2_contracts::{CompactToolOutput, RunId, ThreadId, TurnItem, TurnItemBody};
use serde_json::{Value, json};

/// Answers kept while their rows are not finished, all threads together.
const MAX_ANSWERS: usize = 256;
/// The bridge may cut a long output, so only its start is compared.
const COMPARED_BYTES: usize = 1024;

pub struct AsideAnswer {
    pub thread: ThreadId,
    pub run: RunId,
    /// The tool as Aside called it, such as goat_call.
    pub tool: String,
    /// The path that ran, such as thread.read.
    pub path: String,
    pub text: String,
    pub meta: Option<Box<CompactToolOutput>>,
}

#[derive(Default)]
pub(super) struct AsideAnswers(VecDeque<AsideAnswer>);

impl AsideAnswers {
    pub(super) fn note(&mut self, mut answer: AsideAnswer) {
        if self.0.len() >= MAX_ANSWERS {
            self.0.pop_front();
        }
        let start = start_of(&answer.text).to_owned();
        answer.text = start;
        self.0.push_back(answer);
    }

    pub(super) fn end_run(&mut self, thread: &ThreadId, run: &RunId) {
        self.0.retain(|a| (&a.thread, &a.run) != (thread, run));
    }

    /// Gives a finished row that shows one of the answers the name and the facts of a GOAT call.
    pub(super) fn recognise(&mut self, thread: &ThreadId, run: &RunId, item: &mut TurnItem) {
        let TurnItemBody::DynamicTool {
            tool_name: Some(tool_name),
            input,
            output: Some(output),
            output_meta,
            ..
        } = &mut item.body
        else {
            return;
        };
        let Some((_, tool)) = tool_name.rsplit_once('.') else {
            return;
        };
        let Some(text) = printed_text(output) else {
            return;
        };
        let shown = start_of(&text);
        let Some(at) = self.0.iter().position(|a| {
            (&a.thread, &a.run, a.tool.as_str(), a.text.as_str()) == (thread, run, tool, shown)
        }) else {
            return;
        };
        let Some(answer) = self.0.remove(at) else {
            return;
        };
        *tool_name = match answer.path.as_str() {
            "code.run" => "goat_run".to_owned(),
            "screen.run" => "goat_screen_run".to_owned(),
            _ => format!("goat.{tool}"),
        };
        *input = json!({ "path": answer.path });
        *output = json!({ "content": [{ "type": "text", "text": text }] });
        *output_meta = answer.meta;
        item.title = None;
    }
}

fn start_of(text: &str) -> &str {
    let text = text.trim();
    &text[..text.floor_char_boundary(COMPARED_BYTES)]
}

/// The text of an ACP tool output.
fn printed_text(output: &Value) -> Option<String> {
    let [block] = output.as_array()?.as_slice() else {
        return None;
    };
    Some(block.pointer("/content/text")?.as_str()?.to_owned())
}
