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

/// How far an element may drift, in CSS pixels: the digits of a clock differ in width.
const MAX_DRIFT: f64 = 4.0;
/// An unnamed picture of at least this width and height may be what a button next to it is about.
const TELLING_PICTURE: f64 = 40.0;
/// How far a clock may be from the time that passed, in seconds.
const MAX_CLOCK_ERROR: f64 = 2.0;

#[derive(Clone)]
pub(super) struct RefGuard {
    request: Arc<ScreenTabRequest>,
    signature: u64,
    /// None when the read left something out, so that only the signature can tell whether the page changed.
    page: Option<Arc<WholePage>>,
    read_at: Instant,
    // A delta reuses the previous handle for each unchanged row, updating its observation id.
    issued: HashMap<Node, u64>,
}

fn key(item: &Value) -> Option<Node> {
    let node = parse_element_ref(item)?;
    Some((
        node.frame_id.map(|s| s.as_str().to_owned()),
        node.backend_node_id,
    ))
}

/// A time of day or a duration, as a clock shows it.
static CLOCK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"\b(\d{1,2}):([0-5]\d):([0-5]\d)\b").expect("a valid pattern")
});

/// Everything a complete read says, with the times in its words set apart.
struct WholePage {
    /// All but the times and the places.
    said: u64,
    rows: Vec<Row>,
}

struct Row {
    node: Option<Node>,
    /// The times in its words, in seconds.
    times: Vec<i64>,
    /// No other row says the same words with another time, as the entries of a log do.
    is_clock: bool,
    /// Left, top, width and height.
    bounds: [f64; 4],
}

impl WholePage {
    fn read(page: &Value, request: &ScreenTabRequest, is_cut: bool) -> Option<Self> {
        let ScreenTabRequest::Observe {
            interactive_only: None | Some(false),
            query: None,
            scope: None,
            full_page: None | Some(true),
            ..
        } = request
        else {
            return None;
        };
        let elements = page["elements"].as_array()?;
        if is_cut || elements.iter().any(hides_something) {
            return None;
        }
        let mut said = DefaultHasher::new();
        for key in ["surfaceGeneration", "url", "frames", "dialog"] {
            page[key].hash(&mut said);
        }
        let mut times_of: HashMap<String, Vec<Vec<i64>>> = HashMap::new();
        let mut rows = Vec::new();
        for element in elements {
            let mut rest = element.as_object()?.clone();
            let bounds = rest.remove("bounds").unwrap_or_default();
            let words = ["name", "text"].map(|key| {
                let words = rest.remove(key).unwrap_or_default();
                words.as_str().unwrap_or_default().to_owned()
            });
            let times: Vec<i64> = words.iter().flat_map(|words| times_in(words)).collect();
            let calm = words.map(|words| CLOCK.replace_all(&words, "0:00:00").into_owned());
            calm.hash(&mut said);
            hash_element(&rest, &mut said);
            let calm = calm.concat();
            times_of
                .entry(calm.clone())
                .or_default()
                .push(times.clone());
            let sides = ["x", "y", "width", "height"];
            let row = Row {
                node: key(element),
                times,
                is_clock: false,
                bounds: sides.map(|side| bounds[side].as_f64().unwrap_or_default()),
            };
            rows.push((calm, row));
        }
        let rows = rows.into_iter().map(|(calm, row)| Row {
            is_clock: times_of[&calm].iter().all(|times| *times == row.times),
            ..row
        });
        Some(Self {
            rows: rows.collect(),
            said: said.finish(),
        })
    }

    /// Whether nothing but clocks changed some seconds later, and none of them is a target.
    fn only_ticked(&self, live: &Self, passed: f64, targets: &[Node]) -> bool {
        let is_near = |was: f64, is: f64| (was - is).abs() <= MAX_DRIFT;
        self.said == live.said
            && self.rows.len() == live.rows.len()
            && self.rows.iter().zip(&live.rows).all(|(was, is)| {
                let [left, top, width, height] =
                    std::array::from_fn(|at| is_near(was.bounds[at], is.bounds[at]));
                if was.times == is.times {
                    return left && top && width && height;
                }
                let is_target = was.node.as_ref().is_some_and(|node| targets.contains(node));
                let mut times = was.times.iter().zip(&is.times);
                top && height
                    && was.is_clock
                    && is.is_clock
                    && !is_target
                    && times.all(|(was, is)| was == is || has_ticked(*was, *is, passed))
            })
    }
}

fn times_in(words: &str) -> impl Iterator<Item = i64> {
    CLOCK.captures_iter(words).map(|time| {
        let part = |at: usize| time[at].parse::<i64>().unwrap_or_default();
        part(1) * 3_600 + part(2) * 60 + part(3)
    })
}

/// Whether a clock went on by the time that passed, also over noon or midnight, or a countdown went back by it.
fn has_ticked(was: i64, is: i64, passed: f64) -> bool {
    let ahead = is - was;
    [ahead, ahead + 43_200, ahead + 86_400, -ahead]
        .into_iter()
        .any(|moved| moved > 0 && (moved as f64 - passed).abs() <= MAX_CLOCK_ERROR)
}

/// Whether an element has more to say than its row does: withheld or shortened words, or a picture without a name.
fn hides_something(element: &Value) -> bool {
    let is_partial = |words: &str| {
        ["[redacted]", "[REDACTED]", "••••"]
            .iter()
            .any(|mark| words.contains(mark))
            || words.ends_with(OBSERVATION_TRUNCATION_MARKER)
    };
    let said = ["name", "text"].map(|key| element[key].as_str().unwrap_or_default());
    let is_picture = matches!(element["role"].as_str(), Some("img" | "image"));
    let is_large = |side: &str| {
        let px = element["bounds"][side].as_f64();
        px.is_some_and(|px| px >= TELLING_PICTURE)
    };
    let omitted = element["omitted"].as_str();
    omitted.is_some_and(|reason| reason != "sensitive")
        || said.into_iter().any(is_partial)
        || is_picture && said[0].is_empty() && is_large("width") && is_large("height")
}

// A credential fill first clicks the observed field. Focus alone does
// not change its identity, and can add an otherwise absent states array.
fn hash_element(fields: &serde_json::Map<String, Value>, state: &mut DefaultHasher) {
    for (name, value) in fields {
        if name != "states" {
            (name, value).hash(state);
        }
    }
    let states = fields.get("states").and_then(Value::as_array);
    for flag in states.into_iter().flatten() {
        if flag != "focused" {
            flag.hash(state);
        }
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
    for element in page["elements"].as_array().into_iter().flatten() {
        if let Some(fields) = element.as_object() {
            hash_element(fields, &mut state);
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
        let mut issued = HashMap::new();
        if delivered["deltaOnly"] == true
            && let Some(old) = previous
        {
            for row in &snapshot.rows {
                if row.shown
                    && let Some(generation) = old.issued.get(&row.key)
                {
                    issued.insert(row.key.clone(), *generation);
                }
            }
        }
        for entry in delivered["elements"].as_array().into_iter().flatten() {
            if let Some(node) = key(&entry["ref"]) {
                issued.insert(node, snapshot.generation);
            }
        }
        Self {
            page: WholePage::read(page, &request, snapshot.cut).map(Arc::new),
            request: Arc::new(request),
            signature: signature(page),
            read_at: Instant::now(),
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
    let (request, seen, targets) = {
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
                || guard.issued.get(&node).copied()
                    != Some(item["generation"].as_u64().ok_or_else(stale)?)
            {
                return Err(stale());
            }
            targets.push(node);
        }
        let seen = (guard.signature, guard.page.clone(), guard.read_at);
        (guard.request.clone(), seen, targets)
    };
    let live = send_and_unwrap(port, thread, (*request).clone(), deadline, false)
        .await
        .map_err(|(error, _)| error)?;
    let (signature_then, page_then, read_at) = seen;
    let is_same = signature(&live.value) == signature_then
        || page_then.is_some_and(|then| {
            let is_cut = live.truncated || live.value["truncated"] == true;
            WholePage::read(&live.value, &request, is_cut).is_some_and(|now| {
                then.only_ticked(&now, read_at.elapsed().as_secs_f64(), &targets)
            })
        });
    let mut table = tabs.lock().unwrap();
    let snapshot = table
        .tabs
        .get_mut(id)
        .and_then(|t| t.last_observation.as_mut())
        .ok_or_else(stale)?;
    if !snapshot
        .guard
        .as_ref()
        .is_some_and(|g| Arc::ptr_eq(&request, &g.request))
    {
        return Err(stale());
    }
    if !is_same {
        snapshot.guard = None;
        // An invalidated delta must be followed by a full set of fresh handles.
        snapshot.truncated = true;
        return Err(stale());
    }
    Ok(())
}
