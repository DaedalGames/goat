//! Element handles stay local to the host. Only the frame and node ids cross the relay.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};

type TabBindings = Mutex<super::super::child::Bindings>;

/// A cell can stop during dispatch or while its reply is being written.
/// All steps of a batch address one real tab and share a single reply.
pub(in crate::screen) struct PendingMutation<'a> {
    tabs: &'a TabBindings,
    dispatching: Option<String>,
    awaiting_delivery: Option<String>,
    verified: Option<String>,
}

impl<'a> PendingMutation<'a> {
    pub(super) fn new(tabs: &'a TabBindings) -> Self {
        Self {
            tabs,
            dispatching: None,
            awaiting_delivery: None,
            verified: None,
        }
    }

    pub(super) fn arm(&mut self, tab: &ScreenTabRef) {
        self.dispatching = Some(tab.tab_id.as_str().to_owned());
    }

    pub(super) fn answered(&mut self, method: TabMethod, frame: &Value, body: &Value) {
        // No receipt can resolve a possibly committed effect. Only a fresh
        // observation in a later reply or closing the tab can do that.
        if body["error"]["safety"]["possibleCommit"] == true {
            return;
        }
        let dispatched = self.dispatching.take();
        if body.get("result").is_none() {
            return;
        }
        if dispatched.is_some() {
            self.awaiting_delivery = dispatched;
        }
        if matches!(method, TabMethod::Observe | TabMethod::Close)
            && let Some(id) = frame["targetRef"]["id"].as_str()
        {
            self.verified = self
                .tabs
                .lock()
                .unwrap()
                .tabs
                .get(id)
                .map(|tab| tab.tab.tab_id.as_str().to_owned());
        }
    }

    pub(in crate::screen) fn delivered(mut self) {
        self.awaiting_delivery = None;
        if let Some(id) = self.verified.take() {
            self.tabs.lock().unwrap().unverified_actions.remove(&id);
        }
    }
}

impl Drop for PendingMutation<'_> {
    fn drop(&mut self) {
        if let Some(id) = self
            .dispatching
            .take()
            .or_else(|| self.awaiting_delivery.take())
        {
            self.tabs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .unverified_actions
                .insert(id);
        }
    }
}

type Node = (Option<String>, u64);

/// Rows compared on each side of a target.
const MAX_SIDE_ROWS: usize = 64;
/// How far a target may move against what surrounds it, in CSS pixels.
const MAX_DRIFT: f64 = 4.0;
/// An unnamed picture of at least this width and height may be what the target is about.
const TELLING_PICTURE: f64 = 96.0;
const MAX_NESTING: usize = 128;

#[derive(Clone)]
pub(super) struct RefGuard {
    request: Arc<ScreenTabRequest>,
    signature: u64,
    // A delta reuses the previous handle for each unchanged row, updating its observation id.
    issued: HashMap<Node, (u64, Identity)>,
}

/// What must stay the same for a ref to still mean the element the agent saw.
#[derive(Clone)]
enum Identity {
    /// The element, the rows that say what it acts on, and where it is among them.
    Local {
        words: u64,
        offsets: Vec<Option<(f64, f64)>>,
    },
    /// Its surroundings cannot tell it apart, so only an unchanged page will do.
    Page,
}

impl Identity {
    fn holds(&self, live: &Self) -> bool {
        let (
            Self::Local { words, offsets },
            Self::Local {
                words: live_words,
                offsets: live_offsets,
            },
        ) = (self, live)
        else {
            return false;
        };
        words == live_words
            && offsets.len() == live_offsets.len()
            && offsets.iter().zip(live_offsets).all(|pair| match pair {
                (Some(was), Some(is)) => {
                    (was.0 - is.0).abs() <= MAX_DRIFT && (was.1 - is.1).abs() <= MAX_DRIFT
                }
                (was, is) => was.is_none() && is.is_none(),
            })
    }
}

fn key(item: &Value) -> Option<Node> {
    let node = parse_element_ref(item)?;
    Some((
        node.frame_id.map(|s| s.as_str().to_owned()),
        node.backend_node_id,
    ))
}

fn hash_of(value: impl Hash) -> u64 {
    let mut state = DefaultHasher::new();
    value.hash(&mut state);
    state.finish()
}

fn has_state(element: &Value, wanted: &[&str]) -> bool {
    let mut states = element["states"].as_array().into_iter().flatten();
    states.any(|state| state.as_str().is_some_and(|s| wanted.contains(&s)))
}

/// Times with seconds, which a clock changes without changing what a control does.
static CLOCK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"\b\d{1,2}:\d{2}:\d{2}\b").expect("a valid pattern")
});

struct Row<'a> {
    element: &'a Value,
    parent: Option<usize>,
    /// The page has a parent for it that is no row.
    orphan: bool,
    label: u64,
    words: u64,
    /// Not all of its words are known.
    opaque: bool,
    timed: bool,
}

impl Row<'_> {
    fn is_dialog(&self) -> bool {
        matches!(
            self.element["role"].as_str(),
            Some("dialog" | "alertdialog")
        )
    }

    fn words(&self, masks_clock: bool) -> u64 {
        if !masks_clock || !self.timed {
            return self.words;
        }
        let said = ["name", "text"]
            .map(|key| CLOCK.replace_all(self.element[key].as_str().unwrap_or_default(), ""));
        hash_of((&self.element["role"], said, &self.element["href"]))
    }

    fn offset_from(&self, other: &Self) -> Option<(f64, f64)> {
        let place = |row: &Self| {
            let bounds = &row.element["bounds"];
            Some((bounds["x"].as_f64()?, bounds["y"].as_f64()?))
        };
        let (own, other) = (place(self)?, place(other)?);
        Some((own.0 - other.0, own.1 - other.1))
    }
}

/// Why no more rows are compared on one side of a target.
#[derive(PartialEq)]
enum End {
    Boundary,
    Limit,
    Page,
}

/// The rows of one observed page, to find out what surrounds a target.
struct Surroundings<'a> {
    page: u64,
    rows: Vec<Row<'a>>,
    at: HashMap<Node, usize>,
    frames: HashMap<&'a str, &'a Value>,
    labels: HashMap<u64, usize>,
    /// How many rows with a label have the same words before or after them.
    sides: HashMap<(u64, bool, u64), usize>,
    /// Whether the page goes on before the first row and after the last one.
    goes_on: [bool; 2],
}

impl<'a> Surroundings<'a> {
    /// None when the read left out the rows that would tell its elements apart.
    fn read(page: &'a Value, request: &ScreenTabRequest, cut: bool) -> Option<Self> {
        let ScreenTabRequest::Observe {
            interactive_only,
            query,
            scope,
            full_page,
            ..
        } = request
        else {
            return None;
        };
        if *interactive_only == Some(true) || query.is_some() {
            return None;
        }
        let elements = page["elements"].as_array()?;
        let whole = match page["wholeElements"].as_u64() {
            _ if !cut => usize::MAX,
            Some(count) => count as usize,
            None => 0,
        };
        let node_of = |element: &Value, key: &str| {
            let frame = element["frameId"].as_str().map(str::to_owned);
            Some((frame, element[key].as_u64()?))
        };
        let at: HashMap<Node, usize> = elements
            .iter()
            .enumerate()
            .filter_map(|(index, element)| Some((node_of(element, "backendNodeId")?, index)))
            .collect();
        let frames: HashMap<&str, &Value> = page["frames"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|frame| Some((frame["frameId"].as_str()?, frame)))
            .collect();
        let parent_of = |element: &Value| {
            let (frame, parent) = node_of(element, "parentBackendNodeId")?;
            // The parent of a frame's first elements is the <iframe> in the document around it.
            let outer = frame
                .as_deref()
                .and_then(|id| frames.get(id)?["parentFrameId"].as_str());
            let outer = outer.map(str::to_owned);
            at.get(&(frame, parent))
                .or_else(|| at.get(&(outer, parent)))
                .copied()
        };
        let rows: Vec<Row> = elements
            .iter()
            .enumerate()
            .map(|(index, element)| {
                let kind = &element["field"]["kind"];
                let label = (&element["role"], &element["name"], &element["text"], kind);
                let said = || {
                    ["name", "text"]
                        .into_iter()
                        .filter_map(|key| element[key].as_str())
                };
                let is_wide = |side: &str| {
                    element["bounds"][side]
                        .as_f64()
                        .is_some_and(|px| px >= TELLING_PICTURE)
                };
                let parent = parent_of(element);
                Row {
                    element,
                    orphan: parent.is_none() && element["parentBackendNodeId"].is_u64(),
                    parent,
                    label: hash_of(label),
                    words: hash_of((
                        label,
                        &element["href"],
                        &element["level"],
                        &element["omitted"],
                    )),
                    opaque: index >= whole
                        || element["omitted"]
                            .as_str()
                            .is_some_and(|reason| reason != "sensitive")
                        || said().any(|s| {
                            s.contains("[REDACTED]") || s.ends_with(OBSERVATION_TRUNCATION_MARKER)
                        })
                        || (element["role"] == "img"
                            && element["name"].is_null()
                            && is_wide("width")
                            && is_wide("height")),
                    timed: said().any(|s| CLOCK.is_match(s)),
                }
            })
            .collect();
        let mut labels = HashMap::new();
        for row in &rows {
            *labels.entry(row.label).or_default() += 1;
        }
        // A button elsewhere can act on what is chosen anywhere on the page.
        let chosen: Vec<_> = elements
            .iter()
            .filter(|element| has_state(element, &["checked", "mixed", "selected", "pressed"]))
            .map(|element| {
                (
                    &element["frameId"],
                    &element["backendNodeId"],
                    has_state(element, &["mixed"]),
                )
            })
            .collect();
        let partial = scope.is_some() || *full_page == Some(false);
        let mut surroundings = Self {
            page: hash_of((
                &page["surfaceGeneration"],
                &page["url"],
                &page["dialog"],
                chosen,
            )),
            rows,
            at,
            frames,
            labels,
            sides: HashMap::new(),
            goes_on: [partial, partial || cut],
        };
        for index in 0..surroundings.rows.len() {
            for after in [false, true] {
                if surroundings.has_twin(index) {
                    let side = surroundings.side_words(index, after);
                    *surroundings.sides.entry(side).or_default() += 1;
                }
            }
        }
        Some(surroundings)
    }

    fn has_twin(&self, index: usize) -> bool {
        self.labels[&self.rows[index].label] > 1
    }

    /// The rows of the same document on one side, up to a row with the same label or the heading of a section.
    fn side(&self, index: usize, after: bool) -> (Vec<usize>, End) {
        let target = &self.rows[index];
        let path: Box<dyn Iterator<Item = usize>> = if after {
            Box::new(index + 1..self.rows.len())
        } else {
            Box::new((0..index).rev())
        };
        let mut side = Vec::new();
        for next in
            path.filter(|&next| self.rows[next].element["frameId"] == target.element["frameId"])
        {
            let row = &self.rows[next];
            if row.label == target.label {
                return (side, End::Boundary);
            }
            if side.len() == MAX_SIDE_ROWS {
                return (side, End::Limit);
            }
            side.push(next);
            if row.element["role"] == "heading" && !self.has_twin(next) {
                return (side, End::Boundary);
            }
        }
        (side, End::Page)
    }

    fn side_words(&self, index: usize, after: bool) -> (u64, bool, u64) {
        let (side, _) = self.side(index, after);
        let words: Vec<u64> = side.iter().map(|&row| self.rows[row].words).collect();
        (self.rows[index].label, after, hash_of(words))
    }

    fn ancestors(&self, index: usize) -> impl Iterator<Item = usize> {
        std::iter::successors(self.rows[index].parent, |&row| self.rows[row].parent)
            .take(MAX_NESTING)
    }

    fn inside(&self, index: usize) -> impl Iterator<Item = usize> {
        (index + 1..self.rows.len())
            .take_while(move |&row| self.ancestors(row).any(|around| around == index))
    }

    /// The rows of the dialog a target is in. Where the page's own containers are no rows, a dialog that began shortly
    /// before the target counts as around it.
    fn dialog_rows(&self, index: usize) -> Vec<usize> {
        if let Some(dialog) = self
            .ancestors(index)
            .find(|&row| self.rows[row].is_dialog())
        {
            return self.inside(dialog).collect();
        }
        let is_known = |row: usize| !self.rows[row].orphan;
        if is_known(index) && self.ancestors(index).all(is_known) {
            return Vec::new();
        }
        let frame = &self.rows[index].element["frameId"];
        let near = index.saturating_sub(MAX_SIDE_ROWS)..index;
        let mut before = near
            .rev()
            .filter(|&row| self.rows[row].element["frameId"] == *frame);
        before
            .find(|&row| self.rows[row].is_dialog())
            .map_or_else(Vec::new, |dialog| (dialog..index).collect())
    }

    fn identity(&self, node: &Node) -> Option<Identity> {
        use crate::direct_cdp::{oopif::OOPIF_ID_OFFSET, pierce::CLOSED_SHADOW_ID_OFFSET};
        let index = *self.at.get(node)?;
        // Elements of closed shadow roots come after all others, away from what is around them.
        if (CLOSED_SHADOW_ID_OFFSET..OOPIF_ID_OFFSET).contains(&node.1) {
            return Some(Identity::Page);
        }
        let target = &self.rows[index];
        let has_twin = self.has_twin(index);
        let mut context = BTreeSet::from([index]);
        for after in [false, true] {
            let (side, end) = self.side(index, after);
            let is_unseen = match end {
                End::Boundary => false,
                End::Limit => has_twin,
                End::Page => self.goes_on[usize::from(after)],
            };
            if is_unseen || has_twin && self.sides[&self.side_words(index, after)] > 1 {
                return Some(Identity::Page);
            }
            context.extend(side);
        }
        context.extend(self.ancestors(index));
        context.extend(self.inside(index));
        context.extend(self.dialog_rows(index));
        if context.iter().any(|&row| self.rows[row].opaque) {
            return Some(Identity::Page);
        }
        let mut state = DefaultHasher::new();
        self.page.hash(&mut state);
        let mut frame = target.element["frameId"].as_str();
        for _ in 0..MAX_NESTING {
            let Some(shown) = frame.and_then(|id| self.frames.get(id)) else {
                break;
            };
            shown["url"].hash(&mut state);
            frame = shown["parentFrameId"].as_str();
        }
        for &at in &context {
            let row = &self.rows[at];
            (at == index).hash(&mut state);
            row.words(!has_twin && at != index).hash(&mut state);
            has_state(row.element, &["expanded"]).hash(&mut state);
            has_state(row.element, &["collapsed"]).hash(&mut state);
            if has_twin {
                let field = &row.element["field"];
                (&field["value"], &field["selected"]).hash(&mut state);
            }
        }
        let others = context.iter().filter(|&&at| at != index && !has_twin);
        let others = others.map(|&at| &self.rows[at]).filter(|row| !row.timed);
        Some(Identity::Local {
            words: state.finish(),
            offsets: others.map(|row| target.offset_from(row)).collect(),
        })
    }
}

// Ignore delivery counters and request metadata. Use the same filters and limits on both reads.
fn signature(page: &Value) -> u64 {
    let mut state = DefaultHasher::new();
    for key in [
        "surfaceGeneration",
        "domGeneration",
        "frameGenerations",
        "url",
        "frames",
        "dialog",
    ] {
        page.get(key).hash(&mut state);
    }
    // A credential fill first clicks the observed field. Focus alone does
    // not change its identity, and can add an otherwise absent states array.
    for element in page["elements"].as_array().into_iter().flatten() {
        if let Some(fields) = element.as_object() {
            for (name, value) in fields {
                if name != "states" {
                    (name, value).hash(&mut state);
                }
            }
        }
        for flag in element["states"].as_array().into_iter().flatten() {
            if flag != "focused" {
                flag.hash(&mut state);
            }
        }
    }
    state.finish()
}

impl RefGuard {
    pub(super) fn issued(
        request: ScreenTabRequest,
        page: &Value,
        delivered: &Value,
        snapshot: &StoredTabObservation,
        previous: Option<&Self>,
    ) -> Self {
        let surroundings = Surroundings::read(page, &request, snapshot.cut);
        let identity = |node: &Node| {
            let local = surroundings.as_ref().and_then(|page| page.identity(node));
            local.unwrap_or(Identity::Page)
        };
        let mut issued = HashMap::new();
        if delivered["deltaOnly"] == true
            && let Some(old) = previous
        {
            for row in &snapshot.rows {
                if row.shown
                    && let Some((generation, _)) = old.issued.get(&row.key)
                {
                    issued.insert(row.key.clone(), (*generation, identity(&row.key)));
                }
            }
        }
        for entry in delivered["elements"].as_array().into_iter().flatten() {
            if let Some(node) = key(&entry["ref"]) {
                let seen = identity(&node);
                issued.insert(node, (snapshot.generation, seen));
            }
        }
        Self {
            request: Arc::new(request),
            signature: signature(page),
            issued,
        }
    }
}

fn stale() -> Value {
    refused(
        "stale_ref",
        "The page or element has changed since observation. No action was sent.",
        "Call tab.observe() and choose a fresh element ref.",
    )
}

fn refs(args: &Value) -> impl Iterator<Item = &Value> {
    ["ref", "clickedRef", "sourceRef", "destinationRef"]
        .into_iter()
        .filter_map(|k| args.get(k))
        .chain(
            [args, &args["condition"]]
                .into_iter()
                .filter_map(|v| v.get("target"))
                .filter_map(|target| target.get("elementRef").or_else(|| target.get("ref"))),
        )
        .chain(args["condition"].get("ref"))
}

pub(super) async fn verify(
    tabs: &TabBindings,
    id: &str,
    method: TabMethod,
    args: &Value,
    port: &dyn TabPort,
    thread: &goat2_contracts::ThreadId,
    deadline: Instant,
) -> Result<(), Value> {
    let (request, signature_then, targets) = {
        let table = tabs.lock().unwrap();
        let stored = table.tabs.get(id).ok_or_else(stale)?;
        if method.effecting()
            && !matches!(method, TabMethod::Close | TabMethod::Unroute)
            && table
                .unverified_actions
                .contains(stored.tab.tab_id.as_str())
        {
            return Err(refused(
                "observation_required",
                "The previous action may have taken effect. No further action was sent.",
                "Call tab.observe() and check the current page before deciding whether to retry.",
            ));
        }
        if refs(args).next().is_none() {
            return Ok(());
        }
        let snapshot = stored.last_observation.as_ref().ok_or_else(stale)?;
        let guard = snapshot.guard.as_ref().ok_or_else(stale)?;
        let mut targets = Vec::new();
        for item in refs(args) {
            let node = key(item).ok_or_else(stale)?;
            if item.get("targetId").is_some_and(|t| t != id)
                || item["observationId"] != snapshot.observation_id
            {
                return Err(stale());
            }
            let (generation, seen) = guard.issued.get(&node).ok_or_else(stale)?;
            if item["generation"] != *generation {
                return Err(stale());
            }
            targets.push((node, seen.clone()));
        }
        (guard.request.clone(), guard.signature, targets)
    };
    let live = send_and_unwrap(port, thread, (*request).clone(), deadline, false)
        .await
        .map_err(|(error, _)| error)?;
    let changed: Vec<Node> = if signature(&live.value) == signature_then {
        Vec::new()
    } else {
        let cut = live.truncated || live.value["truncated"] == true;
        let page = Surroundings::read(&live.value, &request, cut);
        let is_same = |(node, seen): &(Node, Identity)| {
            let now = page.as_ref().and_then(|page| page.identity(node));
            now.is_some_and(|now| seen.holds(&now))
        };
        let changed = targets.into_iter().filter(|target| !is_same(target));
        changed.map(|(node, _)| node).collect()
    };
    let mut table = tabs.lock().unwrap();
    let snapshot = table
        .tabs
        .get_mut(id)
        .and_then(|t| t.last_observation.as_mut())
        .ok_or_else(stale)?;
    let guard = snapshot
        .guard
        .as_mut()
        .filter(|guard| Arc::ptr_eq(&request, &guard.request))
        .ok_or_else(stale)?;
    if changed.is_empty() {
        return Ok(());
    }
    for node in &changed {
        guard.issued.remove(node);
    }
    // A delta would leave out a row whose own words are the same, and with it the fresh handle.
    snapshot.truncated = true;
    Err(stale())
}
