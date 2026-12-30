//! Observation finalization, limits enforcement, cross-frame split-fragment redaction,
//! exact numeric field value preservation, and read-page formatting split from `redact.rs`.

use super::{ROLES, is_sensitive_subframe_url, redact_observed_with, redact_url_with};
use crate::direct_cdp::dynamic_secrets::{DynamicSecretRedactor, DynamicSecrets};
use crate::direct_cdp::sensitive_redaction::redact_cross_frame_fragments;
use serde::Serialize;
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ObserveLimits {
    pub max_elements: usize,
    pub max_text_chars: usize,
    pub max_frames: usize,
    pub max_selected: usize,
    pub max_name_chars: usize,
    pub max_run_chars: usize,
    pub max_url_chars: usize,
}

impl Default for ObserveLimits {
    fn default() -> Self {
        Self {
            max_elements: 4096,
            max_text_chars: 100_000,
            max_frames: 256,
            max_selected: 64,
            max_name_chars: 1024,
            max_run_chars: 4096,
            max_url_chars: 8192,
        }
    }
}

impl ObserveLimits {
    /// Drops the elements `keep` refuses from a finalized observation, and what it counted as omitted for them.
    pub(crate) fn retain(observation: &mut Value, mut keep: impl FnMut(&Value) -> bool) {
        let mut dropped: Vec<String> = Vec::new();
        if let Some(elements) = observation["elements"].as_array_mut() {
            elements.retain(|el| {
                let kept = keep(el);
                if !kept && let Some(reason) = el["omitted"].as_str() {
                    dropped.push(reason.to_owned());
                }
                kept
            });
        }
        let omitted = &mut observation["omitted"];
        for reason in dropped {
            let total = omitted["total"].as_u64().unwrap_or(0);
            omitted["total"] = json!(total.saturating_sub(1));
            match omitted["byReason"][&reason].as_u64() {
                Some(count) if count > 1 => omitted["byReason"][&reason] = json!(count - 1),
                _ => {
                    if let Some(reasons) = omitted["byReason"].as_object_mut() {
                        reasons.remove(&reason);
                    }
                }
            }
        }
    }

    /// Leaves the main part of a page that has one with words, and otherwise everything but its navigation and footer.
    /// What no part is known for stays: frames of other sites and closed shadow roots.
    pub(crate) fn keep_main(observation: &mut Value) {
        let speaks = |el: &Value| {
            let mut words = ["text", "name"].iter().filter_map(|key| el[*key].as_str());
            words.any(|words| words.chars().any(char::is_alphanumeric))
        };
        let is_in = |el: &Value, region: &str| el["flow"]["region"] == region;
        let all = observation["elements"].as_array();
        let all = all.map(Vec::as_slice).unwrap_or_default();
        if all.iter().any(|el| is_in(el, "main") && speaks(el)) {
            Self::retain(observation, |el| {
                el["flow"].is_null() || is_in(el, "main") || is_in(el, "live")
            });
            observation["part"] = json!("main");
        } else if all.iter().any(|el| !is_in(el, "side") && speaks(el)) {
            Self::retain(observation, |el| !is_in(el, "side"));
        }
    }

    /// Marks an observation as cut by extra elements.
    pub(crate) fn count_cut(observation: &mut Value, extra: usize) {
        observation["truncated"] = json!(true);
        let omitted = &mut observation["omitted"];
        let more = |count: &Value| json!(count.as_u64().unwrap_or(0).saturating_add(extra as u64));
        omitted["total"] = more(&omitted["total"]);
        omitted["byReason"]["cap"] = more(&omitted["byReason"]["cap"]);
    }

    /// Cuts an observation that was finalized without lower limits to these, as [finalize_observation] does. What the
    /// caller's limits leave out has been there for the redaction. Returns whether the observation is cut.
    pub(crate) fn cut(&self, observation: &mut Value) -> bool {
        let limits = self;
        let count = observation["elements"].as_array().map_or(0, Vec::len);
        let extra = count.saturating_sub(limits.max_elements);
        let mut at = 0;
        Self::retain(observation, |_| {
            at += 1;
            at <= limits.max_elements
        });
        let mut truncated = observation["truncated"] == true;
        let mut budget = limits.max_text_chars;
        // Whether the shared budget, and not a text's own limit, has shortened something.
        let spent = std::cell::Cell::new(false);
        let mut whole = 0;
        let mut clip = |value: &mut Value, cap: usize| {
            if let Value::String(text) = value {
                spent.set(spent.get() || budget < cap && text.chars().nth(budget).is_some());
                *text = clamp(std::mem::take(text), cap, &mut budget, &mut truncated);
            }
        };
        clip(&mut observation["title"], limits.max_name_chars);
        clip(&mut observation["url"], limits.max_url_chars);
        for frame in observation["frames"].as_array_mut().into_iter().flatten() {
            if let Some(url) = frame.get_mut("url") {
                clip(url, limits.max_url_chars);
            }
        }
        if let Some(elements) = observation["elements"].as_array_mut() {
            for element in elements.iter_mut().filter_map(Value::as_object_mut) {
                for (key, cap) in [
                    ("name", limits.max_name_chars),
                    ("text", limits.max_run_chars),
                    ("href", limits.max_url_chars),
                ] {
                    if let Some(value) = element.get_mut(key) {
                        clip(value, cap);
                    }
                    if element.get(key).is_some_and(|value| value == "") {
                        element.remove(key);
                    }
                }
                let Some(field) = element.get_mut("field").and_then(Value::as_object_mut) else {
                    whole += usize::from(!spent.get());
                    continue;
                };
                if let Some(value) = field.get_mut("value") {
                    clip(value, limits.max_name_chars);
                }
                if field.get("value").is_some_and(|value| value == "") {
                    field.remove("value");
                }
                for label in field
                    .get_mut("selected")
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten()
                {
                    clip(label, limits.max_name_chars);
                }
                whole += usize::from(!spent.get());
            }
        }
        if let Some(message) = observation.pointer_mut("/dialog/message") {
            clip(message, limits.max_run_chars);
        }
        if extra > 0 {
            truncated = true;
            Self::count_cut(observation, extra);
        }
        observation["limits"] = json!(limits);
        observation["wholeElements"] = json!(whole);
        observation["truncated"] = json!(truncated);
        truncated
    }
}

pub(crate) fn lower_limits(
    requested: Option<&goat2_contracts::screen_relay::ScreenTabObserveLimits>,
) -> ObserveLimits {
    let mut l = ObserveLimits::default();
    if let Some(r) = requested {
        if let Some(n) = r.elements {
            l.max_elements = l.max_elements.min(n as usize);
        }
        if let Some(n) = r.total_chars {
            l.max_text_chars = l.max_text_chars.min(n as usize);
        }
    }
    l
}

pub(super) fn secret_needles(secret: &str) -> Vec<String> {
    let encoded: String = url::form_urlencoded::byte_serialize(secret.as_bytes()).collect();
    vec![secret.to_owned(), encoded.replace('+', "%20"), encoded]
}

/// The static rules, then the tab's known values in every form [DynamicSecretRedactor] searches.
pub(super) fn clean(s: &str, redactor: Option<&DynamicSecretRedactor>, url: bool) -> String {
    if url {
        redact_url_with(s, redactor)
    } else {
        redact_observed_with(s, redactor)
    }
}

fn clamp(s: String, limit: usize, remaining: &mut usize, cut: &mut bool) -> String {
    let mut chars = s.chars();
    let cap = limit.min(*remaining);
    let out: String = chars.by_ref().take(cap).collect();
    let len = out.chars().count();
    *remaining = remaining.saturating_sub(len);
    if chars.next().is_some() {
        *cut = true;
        if cap == 0 {
            out
        } else {
            format!("{out}…[truncated]")
        }
    } else {
        out
    }
}

pub(crate) fn finalize_observation(
    raw: &Value,
    limits: &ObserveLimits,
    secrets: &DynamicSecrets,
) -> (Value, bool) {
    let redactor = DynamicSecretRedactor::strict(secrets);
    let redactor = redactor.as_ref();
    let mut budget = limits.max_text_chars;
    let mut truncated = false;
    let mut reasons: HashMap<String, usize> = HashMap::new();
    let mut add = |reason: &str, n: usize| {
        if n > 0 {
            let count = reasons.entry(reason.to_string()).or_default();
            *count = count.saturating_add(n);
        }
    };
    let omitted = raw["omittedCap"].as_u64().unwrap_or(0) as usize;
    if omitted > 0 {
        truncated = true;
        add("cap", omitted);
    }
    let title = clamp(
        clean(raw["title"].as_str().unwrap_or(""), redactor, false),
        limits.max_name_chars,
        &mut budget,
        &mut truncated,
    );
    let url = clamp(
        clean(raw["url"].as_str().unwrap_or(""), redactor, true),
        limits.max_url_chars,
        &mut budget,
        &mut truncated,
    );
    let frames_raw = raw["frames"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let extra = frames_raw.len().saturating_sub(limits.max_frames);
    if extra > 0 {
        truncated = true;
        add("cap", extra);
    }
    let mut frames = Vec::new();
    let mut known = HashSet::new();
    let mut omitted_frames = HashSet::new();
    for f in frames_raw.iter().take(limits.max_frames) {
        let Some(id) = f["frameId"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 256)
        else {
            add("unresolved", 1);
            continue;
        };
        let id = id.to_string();
        known.insert(id.clone());
        let parent = f["parentFrameId"]
            .as_str()
            .filter(|s| s.len() <= 256)
            .map(|s| clean(s, redactor, false));
        let mut v = json!({"frameId":clean(&id, redactor, false),"parentFrameId":parent});
        let sensitive_frame = f["parentFrameId"].as_str().is_some()
            && f["url"].as_str().is_some_and(is_sensitive_subframe_url);
        if let Some(reason) = f["omitted"]
            .as_str()
            .filter(|r| ["cross_origin", "unresolved"].contains(r))
            .or(if sensitive_frame {
                Some("cross_origin")
            } else {
                None
            })
        {
            omitted_frames.insert(id);
            add(reason, 1);
            v["omitted"] = json!(reason);
        } else if let Some(u) = f["url"].as_str() {
            v["url"] = json!(clamp(
                clean(u, redactor, true),
                limits.max_url_chars,
                &mut budget,
                &mut truncated
            ));
        }
        frames.push(v);
    }
    let items = raw["elements"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut elements = Vec::new();
    let masked_texts = masked_texts(raw, redactor);
    for (i, e) in items.iter().enumerate() {
        if i >= limits.max_elements {
            truncated = true;
            add("cap", items.len() - i);
            break;
        }
        let id = e["frameId"].as_str().unwrap_or("");
        if !known.contains(id) || omitted_frames.contains(id) {
            add(
                if omitted_frames.contains(id) {
                    "cross_origin"
                } else if extra > 0 {
                    "cap"
                } else {
                    "unresolved"
                },
                1,
            );
            continue;
        }
        let Some(node) = e["backendNodeId"].as_u64() else {
            add("unresolved", 1);
            continue;
        };
        let role = e["role"]
            .as_str()
            .filter(|s| ROLES.contains(s))
            .unwrap_or("generic");
        let mut v = json!({"frameId":clean(id, redactor, false),"backendNodeId":node,"parentBackendNodeId":e["parentBackendNodeId"].as_u64(),"role":role});
        let states: Vec<_> = e["states"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| {
                [
                    "active",
                    "checked",
                    "mixed",
                    "disabled",
                    "expanded",
                    "collapsed",
                    "pressed",
                    "selected",
                    "focused",
                    "pointer",
                    "occluded",
                    "offscreen",
                    "readonly",
                    "required",
                    "invalid",
                    "modal",
                ]
                .contains(s)
            })
            .take(16)
            .collect();
        if !states.is_empty() {
            v["states"] = json!(states);
        }
        if let Some(level) = e["level"].as_u64().filter(|n| (1..=6).contains(n)) {
            v["level"] = json!(level);
        }
        if let Some(bounds) = e["bounds"].as_object() {
            let nums: Option<Vec<f64>> = ["x", "y", "width", "height"]
                .iter()
                .map(|k| bounds.get(*k)?.as_f64().filter(|n| n.is_finite()))
                .collect();
            if let Some(n) = nums {
                v["bounds"] = json!({"x":n[0],"y":n[1],"width":n[2],"height":n[3]});
            }
        }
        let sensitive = e["sensitive"] == true || e["omitted"] == "sensitive";
        let reason = if sensitive {
            Some("sensitive")
        } else {
            e["omitted"].as_str().filter(|r| {
                [
                    "cross_origin",
                    "closed_shadow",
                    "unresolved",
                    "cap",
                    "strict",
                ]
                .contains(r)
            })
        };
        if let Some(reason) = reason {
            add(reason, 1);
            v["omitted"] = json!(reason);
            if sensitive && e["field"].is_object() {
                let f = &e["field"];
                let mut field = json!({"kind":field_kind(&f["kind"]),"filled":f["filled"].as_bool().unwrap_or(false)});
                if let Some(r) = f["required"].as_bool() {
                    field["required"] = json!(r);
                }
                v["field"] = field;
            }
            elements.push(v);
            continue;
        }
        for (key, cap, is_url) in [
            ("name", limits.max_name_chars, false),
            ("text", limits.max_run_chars, false),
            ("href", limits.max_url_chars, true),
        ] {
            let masked = masked_texts.get(&i).filter(|_| key == "text");
            if let Some(s) = masked.map(String::as_str).or_else(|| e[key].as_str()) {
                let s = clamp(clean(s, redactor, is_url), cap, &mut budget, &mut truncated);
                if !s.is_empty() {
                    v[key] = json!(s);
                }
            }
        }
        if let Some(f) = e["field"].as_object() {
            let kind = field_kind(f.get("kind").unwrap_or(&Value::Null));
            let mut field = serde_json::Map::new();
            field.insert("kind".into(), json!(kind));
            field.insert(
                "filled".into(),
                json!(f.get("filled").and_then(Value::as_bool).unwrap_or(false)),
            );
            for k in ["required", "checked"] {
                if let Some(x) = f.get(k).and_then(Value::as_bool) {
                    field.insert(k.into(), json!(x));
                }
            }
            // Preserve exact DOM `el.value` string for non-sensitive `<input type="number|range">`
            // so 64-bit integer values never suffer Chromium 32-bit float precision loss.
            if matches!(kind, "number" | "range")
                && let Some(raw_num) = f.get("value").and_then(Value::as_str)
                && !raw_num.is_empty()
            {
                let safe_num = clamp(
                    clean(raw_num, redactor, false),
                    limits.max_name_chars,
                    &mut budget,
                    &mut truncated,
                );
                if !safe_num.is_empty() {
                    field.insert("value".into(), json!(safe_num));
                }
            }
            if let Some(selected) = f.get("selected").and_then(Value::as_array) {
                if selected.len() > limits.max_selected {
                    truncated = true;
                }
                let labels: Vec<Value> = selected
                    .iter()
                    .take(limits.max_selected)
                    .filter_map(Value::as_str)
                    .map(|s| {
                        json!(clamp(
                            clean(s, redactor, false),
                            limits.max_name_chars,
                            &mut budget,
                            &mut truncated
                        ))
                    })
                    .collect();
                field.insert("selected".into(), json!(labels));
            }
            v["field"] = Value::Object(field);
        }
        if e["flow"].is_object() {
            v["flow"] = page_flow(&e["flow"]);
        }
        elements.push(v);
    }
    if let Some(redactor) = redactor {
        let _ =
            redact_cross_frame_fragments(&mut elements, &redactor.secret_values(), "[REDACTED]");
    }
    let total: usize = reasons.values().fold(0usize, |a, b| a.saturating_add(*b));
    let reference = json!({"threadId":clean(raw["ref"]["threadId"].as_str().unwrap_or(""), redactor, false).chars().take(256).collect::<String>(),"tabId":clean(raw["ref"]["tabId"].as_str().unwrap_or(""), redactor, false).chars().take(256).collect::<String>(),"generation":raw["ref"]["generation"].as_u64().unwrap_or(0)});
    let mut result = json!({"version":1,"ref":reference,"surfaceGeneration":raw["surfaceGeneration"].as_u64().unwrap_or(0),"url":url,"title":title,"frames":frames,"elements":elements,"truncated":truncated,"omitted":{"total":total,"byReason":reasons},"limits":limits});
    if raw["contentType"] == "application/pdf" {
        result["contentType"] = json!("application/pdf");
    }
    if let Some(dialog) = raw.get("dialog").filter(|v| v.is_object()) {
        let mut dlg = json!({"type":dialog["type"].as_str().filter(|s| ["alert","confirm","prompt","beforeunload"].contains(s)).unwrap_or("alert"),"message":clamp(clean(dialog["message"].as_str().unwrap_or(""),redactor,false),limits.max_run_chars,&mut budget,&mut truncated)});
        if let Some(seq) = dialog.get("seq").and_then(Value::as_u64) {
            dlg["seq"] = json!(seq);
        }
        result["dialog"] = dlg;
        result["truncated"] = json!(truncated);
    }
    (result, truncated)
}

fn field_kind(v: &Value) -> &str {
    v.as_str()
        .filter(|s| {
            [
                "text",
                "password",
                "email",
                "number",
                "tel",
                "url",
                "search",
                "date",
                "textarea",
                "contenteditable",
                "select",
                "checkbox",
                "radio",
                "range",
                "file",
                "other",
            ]
            .contains(s)
        })
        .unwrap_or("other")
}

/// Where a text of a read is on its page: ids and numbers only, so that no word gets past the redaction in here.
fn page_flow(flow: &Value) -> Value {
    let mut place = json!({});
    for key in [
        "block", "link", "item", "depth", "ordinal", "table", "row", "col", "pre",
    ] {
        if let Some(n) = flow[key].as_u64() {
            place[key] = json!(n);
        }
    }
    if let Some(region) = flow["region"].as_str() {
        let known = ["main", "live"].into_iter().find(|known| *known == region);
        place["region"] = json!(known.unwrap_or("side"));
    }
    place
}

/// Whether two elements of a read share this part of the page.
fn share(a: &Value, b: &Value, part: &str) -> bool {
    a["flow"][part].is_u64() && a["flow"][part] == b["flow"][part] && a["frameId"] == b["frameId"]
}

/// Whether texts hold a secret together that none of them holds alone. Rules read a line break or a tab as the end of a
/// value, so they look at the texts as one line.
fn hide_together(texts: &[&str], redactor: Option<&DynamicSecretRedactor>) -> bool {
    ["", " "].into_iter().any(|gap| {
        let whole = one_spaced(&texts.join(gap));
        clean(&whole, redactor, false) != whole
    })
}

/// The texts of a read by their place in raw, masked. A page may break a card number or a key with a link, a line
/// break or a box, and a read puts the pieces next to each other again: pieces that only give it away together are
/// masked whole.
fn masked_texts(raw: &Value, redactor: Option<&DynamicSecretRedactor>) -> HashMap<usize, String> {
    let items = raw["elements"].as_array();
    let items = items.map(Vec::as_slice).unwrap_or_default();
    let mut texts = HashMap::new();
    let mut places = HashMap::new();
    let mut order = Vec::new();
    for (at, item) in items.iter().enumerate() {
        let Some(text) = item["text"].as_str().filter(|_| item["flow"].is_object()) else {
            continue;
        };
        let mut masked = clean(text, redactor, false);
        if hide_together(&[&masked], redactor) {
            masked = clean(&one_spaced(&masked), redactor, false);
        }
        texts.insert(at, masked);
        order.push(at);
        places.extend(item["backendNodeId"].as_u64().map(|id| (id, at)));
    }
    let mut hidden: HashSet<usize> = HashSet::new();
    for part in ["block", "pre"] {
        for run in order.chunk_by(|a, b| share(&items[*a], &items[*b], part)) {
            let words = |run: &[usize]| run.iter().map(|at| texts[at].as_str()).collect::<Vec<_>>();
            if run.len() < 2 || !hide_together(&words(run), redactor) {
                continue;
            }
            let pairs = run.windows(2);
            let close: Vec<_> = pairs
                .filter(|pair| hide_together(&words(pair), redactor))
                .collect();
            hidden.extend(close.iter().copied().flatten());
            let mask = "[REDACTED]";
            let left = run.iter().map(|at| {
                if hidden.contains(at) {
                    mask
                } else {
                    &texts[at]
                }
            });
            if hide_together(&left.collect::<Vec<_>>(), redactor) {
                hidden.extend(run);
            }
        }
    }
    for direct in raw["directTexts"].as_array().into_iter().flatten() {
        let own = direct["texts"].as_array().into_iter().flatten();
        let own = own.filter_map(|text| Some(clean(text.as_str()?, redactor, false)));
        let own: Vec<String> = own.collect();
        if hide_together(
            &own.iter().map(String::as_str).collect::<Vec<_>>(),
            redactor,
        ) {
            let ids = direct["ids"].as_array().into_iter().flatten();
            hidden.extend(ids.filter_map(|id| places.get(&id.as_u64()?)));
        }
    }
    for at in hidden {
        texts.insert(at, "[REDACTED]".to_owned());
    }
    texts
}

/// One line of a page read as text, or a whole table or code block.
struct PageRow<'a> {
    frame: &'a Value,
    body: Cow<'a, str>,
    /// What a list puts before the line.
    lead: String,
    /// The level of a heading.
    heading: Option<usize>,
    is_link: bool,
    href: Option<&'a str>,
}

fn words_of(element: &Value) -> &str {
    let words = |key: &str| {
        let text = element[key].as_str();
        text.filter(|text| !text.trim().is_empty())
    };
    let name = || words("name").filter(|_| element["role"] != "text");
    words("text").or_else(name).unwrap_or_default()
}

fn level_of(element: &Value) -> usize {
    element["level"].as_u64().unwrap_or(2).clamp(1, 6) as usize
}

fn one_spaced(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The texts of one line in a row, each link around its own words.
fn inline_text(line: &[&Value], markdown: bool) -> String {
    let mut out = String::new();
    for (at, element) in line.iter().enumerate() {
        let words = words_of(element);
        let (inner, name) = (words.trim(), element["text"].is_null());
        let repeats = |before: &&Value| {
            element["href"].is_string()
                && before["href"] == element["href"]
                && words_of(before).trim() == inner
        };
        if at > 0 && repeats(&line[at - 1]) {
            continue;
        }
        match element["href"].as_str().filter(|_| markdown) {
            Some(href) if !inner.is_empty() => {
                let start = words.len() - words.trim_start().len();
                let end = words.trim_end().len();
                out += &format!("{}[{inner}]({href}){}", &words[..start], &words[end..]);
            }
            _ if name => out += &format!(" {inner} "),
            _ => out += words,
        }
    }
    one_spaced(&out)
}

fn code_block(code: &[&Value], markdown: bool) -> String {
    let mut text = String::new();
    for (at, element) in code.iter().enumerate() {
        if at > 0 && !share(code[at - 1], element, "block") {
            text.push('\n');
        }
        text += element["text"].as_str().unwrap_or_default();
    }
    let text = text.trim_matches('\n');
    if !markdown || text.trim().is_empty() {
        return text.to_owned();
    }
    let ticks = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(ticks.max(2) + 1);
    format!("{fence}\n{text}\n{fence}")
}

fn table_text(cells: &[&Value], markdown: bool) -> String {
    let mut rows: Vec<Vec<String>> = Vec::new();
    for (at, element) in cells.iter().enumerate() {
        let before = at.checked_sub(1).map(|before| cells[before]);
        if !before.is_some_and(|before| share(before, element, "row")) {
            rows.push(Vec::new());
        }
        let Some(row) = rows.last_mut() else { continue };
        let col = element["flow"]["col"].as_u64().unwrap_or(0).min(255) as usize;
        if row.len() <= col {
            row.resize(col + 1, String::new());
        }
        if !before.is_some_and(|before| share(before, element, "block")) {
            row[col].push(' ');
        }
        row[col] += &inline_text(&[element], markdown);
    }
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut lines = Vec::new();
    for mut row in rows {
        row.resize(width, String::new());
        let cells: Vec<String> = row.iter().map(|cell| one_spaced(cell)).collect();
        if !markdown {
            lines.push(cells.join("\t"));
            continue;
        }
        let cells: Vec<String> = cells.iter().map(|cell| cell.replace('|', "\\|")).collect();
        lines.push(format!("| {} |", cells.join(" | ")));
        if lines.len() == 1 {
            lines.push(format!("|{}", " --- |".repeat(width)));
        }
    }
    lines.join("\n")
}

impl<'a> PageRow<'a> {
    /// The row an element is that says nothing about its place.
    fn of(element: &'a Value) -> Self {
        let is = |role: &str| element["role"] == role;
        Self {
            frame: &element["frameId"],
            body: Cow::Borrowed(words_of(element).trim()),
            lead: String::new(),
            heading: is("heading").then(|| level_of(element)),
            is_link: is("link"),
            href: element["href"]
                .as_str()
                .filter(|h| is("link") && !h.is_empty()),
        }
    }

    fn of_line(line: &[&'a Value], markdown: bool, items: &mut HashSet<u64>) -> Self {
        let first = line[0];
        let href = first["href"].as_str();
        // A line that is one link stays apart from its address, so that a repeated title is recognised.
        let one_link = href.is_some() && line.iter().all(|e| share(first, e, "link"));
        let depth = first["flow"]["depth"].as_u64().unwrap_or(0).min(32) as usize;
        let mut lead = "  ".repeat(depth);
        if let Some(item) = first["flow"]["item"].as_u64()
            && items.insert(item)
        {
            lead.truncate(lead.len().saturating_sub(2));
            lead += &match first["flow"]["ordinal"].as_u64() {
                Some(n) => format!("{n}. "),
                None => "- ".to_owned(),
            };
        }
        Self {
            frame: &first["frameId"],
            body: Cow::Owned(inline_text(line, markdown && !one_link)),
            lead,
            heading: first["level"].is_u64().then(|| level_of(first)),
            is_link: one_link,
            href: href.filter(|_| one_link),
        }
    }

    fn of_block(first: &'a Value, body: String) -> Self {
        Self {
            frame: &first["frameId"],
            body: Cow::Owned(body),
            lead: String::new(),
            heading: None,
            is_link: false,
            href: None,
        }
    }

    /// Whether the next row only repeats this one: a heading that is a link comes as both, one inside the other, and
    /// a card often links its picture and its title to the same page. Takes over what it adds.
    fn absorbs(&mut self, next: &Self) -> bool {
        let titled = |row: &Self| row.heading.is_some() || row.is_link;
        if self.body != next.body || self.frame != next.frame || !titled(self) || !titled(next) {
            return false;
        }
        if self.is_link && next.is_link && self.href != next.href {
            return false;
        }
        self.heading = self.heading.or(next.heading);
        self.is_link |= next.is_link;
        self.href = self.href.or(next.href);
        true
    }

    fn line(&self, markdown: bool) -> String {
        if !markdown {
            return self.body.clone().into_owned();
        }
        let label = match self.href {
            Some(href) => format!("[{}]({href})", self.body),
            None => self.body.clone().into_owned(),
        };
        match self.heading {
            Some(level) => format!("{}{} {label}", self.lead, "#".repeat(level)),
            None => format!("{}{label}", self.lead),
        }
    }
}

/// The rows of a read, tables and code blocks whole.
fn page_rows(elements: &[Value], markdown: bool) -> Vec<PageRow<'_>> {
    let elements: Vec<&Value> = elements
        .iter()
        .filter(|element| element.get("omitted").is_none())
        .collect();
    let mut rows: Vec<PageRow> = Vec::new();
    let mut items = HashSet::new();
    let mut rest = elements.as_slice();
    while let Some(first) = rest.first() {
        let flow = &first["flow"];
        let part = ["row", "pre", "block"]
            .into_iter()
            .find(|part| flow[*part].is_u64());
        let whole = if part == Some("row") {
            "table"
        } else {
            part.unwrap_or("block")
        };
        let same =
            |e: &&&Value| share(first, e, whole) && part.is_none_or(|p| e["flow"][p].is_u64());
        let count = rest.iter().take_while(same).count().max(1);
        let (run, after) = rest.split_at(count);
        rest = after;
        let row = match part {
            None => PageRow::of(first),
            Some("row") => PageRow::of_block(first, table_text(run, markdown)),
            Some("pre") => PageRow::of_block(first, code_block(run, markdown)),
            Some(_) => PageRow::of_line(run, markdown, &mut items),
        };
        if !row.body.trim().is_empty() && !rows.last_mut().is_some_and(|last| last.absorbs(&row)) {
            rows.push(row);
        }
    }
    rows
}

pub(crate) fn build_read_page_with_options(
    obs: &Value,
    format: &str,
    offset: usize,
    max_chars: Option<u32>,
) -> Value {
    let markdown = format == "markdown";
    let elements = obs["elements"].as_array();
    let rows = page_rows(elements.map(Vec::as_slice).unwrap_or_default(), markdown);
    let lines: Vec<String> = rows.iter().map(|row| row.line(markdown)).collect();
    let text = lines.join("\n");
    let total_chars = text.chars().count();
    let max = max_chars.map_or(usize::MAX, |n| n as usize);
    let sliced: String = text.chars().skip(offset).take(max).collect();
    let sliced_len = sliced.chars().count();
    let next_offset = offset.saturating_add(sliced_len);
    let has_more = next_offset < total_chars;
    let obs_truncated = obs["truncated"].as_bool().unwrap_or(false);
    let mut out = json!({
        "url": obs["url"],
        "title": obs["title"],
        "format": format,
        "text": sliced,
        "truncated": obs_truncated || has_more,
        "omitted": obs["omitted"],
    });
    // Says that the rest of the page was left out, and that a scope can ask for it.
    if obs["part"].is_string() {
        out["part"] = obs["part"].clone();
    }
    if offset > 0 || has_more {
        out["offset"] = json!(offset);
        out["hasMore"] = json!(has_more);
        if has_more {
            out["nextOffset"] = json!(next_offset);
        }
    }
    out
}
