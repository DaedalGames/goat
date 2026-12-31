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

/// Rows compared on each side of a control whose label occurs once.
const MAX_SIDE_ROWS: usize = 64;
/// How far a target may move by itself, in CSS pixels.
const MAX_DRIFT: f64 = 4.0;
/// An unnamed picture of at least this width and height may be what the target is about.
const TELLING_PICTURE: f64 = 96.0;
/// How far a clock may be from the time that passed, in seconds.
const MAX_CLOCK_ERROR: u64 = 3;
const MAX_NESTING: usize = 128;

#[derive(Clone)]
pub(super) struct RefGuard {
    request: Arc<ScreenTabRequest>,
    signature: u64,
    // A delta reuses the previous handle for each unchanged row, updating its observation id.
    issued: HashMap<Node, (u64, Identity)>,
    read_at: Instant,
    places: Arc<HashMap<Node, Place>>,
}

/// What must stay the same for a ref to still mean the element the agent saw.
#[derive(Clone)]
enum Identity {
    /// The element and the rows that say what it acts on.
    Local {
        words: u64,
        /// The times of day around it, in seconds. The words leave them out.
        times: Vec<u64>,
        is_disabled: bool,
    },
    /// Its surroundings cannot tell it apart, so only an unchanged page will do.
    Page,
}

impl Identity {
    /// Whether this still describes the live page some seconds later.
    fn holds(&self, live: &Self, passed: u64) -> bool {
        const HALF_A_DAY: u64 = 43_200;
        let Self::Local {
            words,
            times,
            is_disabled,
        } = self
        else {
            return false;
        };
        let Self::Local {
            words: live_words,
            times: live_times,
            is_disabled: is_now_disabled,
        } = live
        else {
            return false;
        };
        // A clock went on by the time that passed and a countdown went back by it. Any other new time is another item.
        let has_ticked = |(was, is): (&u64, &u64)| {
            let ahead = (HALF_A_DAY + is % HALF_A_DAY - was % HALF_A_DAY) % HALF_A_DAY;
            was == is
                || [ahead, HALF_A_DAY - ahead]
                    .iter()
                    .any(|moved| moved.abs_diff(passed) <= MAX_CLOCK_ERROR)
        };
        words == live_words
            && (*is_disabled || !is_now_disabled)
            && times.len() == live_times.len()
            && times.iter().zip(live_times).all(has_ticked)
    }
}

fn key(item: &Value) -> Option<Node> {
    let node = parse_element_ref(item)?;
    Some((
        node.frame_id.map(|s| s.as_str().to_owned()),
        node.backend_node_id,
    ))
}

fn node_of(element: &Value, key: &str) -> Option<Node> {
    let frame = element["frameId"].as_str().map(str::to_owned);
    Some((frame, element[key].as_u64()?))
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

struct Place {
    at: (f64, f64),
    /// Text stays with its page. The buttons of a toolbar move together.
    is_text: bool,
}

fn places(page: &Value) -> HashMap<Node, Place> {
    let elements = page["elements"].as_array().into_iter().flatten();
    let place = |element: &Value| {
        let bounds = &element["bounds"];
        let is_control = matches!(
            element["role"].as_str(),
            Some("button" | "link" | "menuitem" | "img" | "image")
        );
        let place = Place {
            at: (bounds["x"].as_f64()?, bounds["y"].as_f64()?),
            is_text: !is_control && element["field"].is_null(),
        };
        Some((node_of(element, "backendNodeId")?, place))
    };
    elements.filter_map(place).collect()
}

/// Whether an element went somewhere most text of its document did not go: not a scroll, but a control moved to another
/// row.
fn moved_alone(node: &Node, then: &HashMap<Node, Place>, now: &HashMap<Node, Place>) -> bool {
    let shift = |node: &Node| {
        let (was, is) = (then.get(node)?.at, now.get(node)?.at);
        Some((is.0 - was.0, is.1 - was.1))
    };
    let is_near = |a: (f64, f64), b: (f64, f64)| {
        (a.0 - b.0).abs() <= MAX_DRIFT && (a.1 - b.1).abs() <= MAX_DRIFT
    };
    let Some(own) = shift(node).filter(|own| !is_near(*own, (0.0, 0.0))) else {
        return false;
    };
    let texts = then
        .iter()
        .filter(|(other, place)| other.0 == node.0 && place.is_text);
    let shifts: Vec<_> = texts.filter_map(|(other, _)| shift(other)).collect();
    let along = shifts.iter().filter(|other| is_near(own, **other)).count();
    along * 2 <= shifts.len()
}

/// A time of day or a duration, as a clock shows it.
static CLOCK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"\b(\d{1,2}):([0-5]\d):([0-5]\d)\b").expect("a valid pattern")
});

struct Row<'a> {
    element: &'a Value,
    /// The document it is in. A closed shadow root counts as one, because its rows come after all others.
    document: (Option<&'a str>, bool),
    parent: Option<usize>,
    label: u64,
    words: u64,
    /// The words without the times in them, and those times in seconds.
    calm_words: u64,
    times: Vec<u64>,
    /// Not all of its words are known.
    is_opaque: bool,
}

impl<'a> Row<'a> {
    fn new(element: &'a Value, parent: Option<usize>, is_whole: bool) -> Self {
        use crate::direct_cdp::{oopif::OOPIF_ID_OFFSET, pierce::CLOSED_SHADOW_ID_OFFSET};
        let said = ["name", "text"].map(|key| element[key].as_str().unwrap_or_default());
        let label = (&element["role"], said, &element["field"]["kind"]);
        let rest = (&element["href"], &element["level"], &element["omitted"]);
        let is_masked = |s: &str| {
            ["[redacted]", "[REDACTED]", "••••"]
                .iter()
                .any(|mark| s.contains(mark))
                || s.ends_with(OBSERVATION_TRUNCATION_MARKER)
        };
        let is_large = ["width", "height"].iter().all(|side| {
            element["bounds"][side]
                .as_f64()
                .is_some_and(|px| px >= TELLING_PICTURE)
        });
        let is_picture = matches!(element["role"].as_str(), Some("img" | "image"));
        let id = element["backendNodeId"].as_u64().unwrap_or_default();
        let is_closed = (CLOSED_SHADOW_ID_OFFSET..OOPIF_ID_OFFSET).contains(&id);
        let times = said
            .iter()
            .flat_map(|s| CLOCK.captures_iter(s))
            .map(|time| {
                let parts = [&time[1], &time[2], &time[3]]
                    .map(|part| part.parse::<u64>().unwrap_or_default());
                parts[0] * 3_600 + parts[1] * 60 + parts[2]
            });
        Self {
            element,
            times: times.collect(),
            document: (element["frameId"].as_str(), is_closed),
            parent,
            label: hash_of(label),
            words: hash_of((label, rest)),
            calm_words: hash_of((
                &element["role"],
                said.map(|s| CLOCK.replace_all(s, "")),
                rest,
            )),
            is_opaque: !is_whole
                || element["omitted"]
                    .as_str()
                    .is_some_and(|reason| reason != "sensitive")
                || said.into_iter().any(is_masked)
                || is_picture && is_large && element["name"].is_null(),
        }
    }

    fn heading_level(&self) -> Option<u64> {
        let is_heading = self.element["role"] == "heading";
        is_heading.then(|| self.element["level"].as_u64().unwrap_or(2))
    }
}

/// The rows of one observed page, to find out what surrounds a target.
struct Surroundings<'a> {
    page: u64,
    rows: Vec<Row<'a>>,
    at: HashMap<Node, usize>,
    /// Whether the page goes on after the last row.
    is_cut: bool,
}

impl<'a> Surroundings<'a> {
    /// None when the read left out rows that would tell its elements apart.
    fn read(page: &'a Value, request: &ScreenTabRequest, is_cut: bool) -> Option<Self> {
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
        let whole = match page["wholeElements"].as_u64() {
            _ if !is_cut => usize::MAX,
            count => count.unwrap_or(0) as usize,
        };
        let nodes = elements.iter().enumerate();
        let at: HashMap<Node, usize> = nodes
            .filter_map(|(index, element)| Some((node_of(element, "backendNodeId")?, index)))
            .collect();
        let parent = |element| at.get(&node_of(element, "parentBackendNodeId")?).copied();
        let rows = elements.iter().enumerate();
        let rows = rows.map(|(index, element)| Row::new(element, parent(element), index < whole));
        // A button can act on what is chosen anywhere on the page.
        let chosen: Vec<_> = elements
            .iter()
            .filter(|element| {
                has_state(
                    element,
                    &[
                        "active", "checked", "expanded", "mixed", "pressed", "selected",
                    ],
                )
            })
            .map(|element| {
                (
                    &element["frameId"],
                    &element["backendNodeId"],
                    has_state(element, &["mixed"]),
                )
            })
            .collect();
        let shown = ["surfaceGeneration", "url", "frames", "dialog"].map(|key| &page[key]);
        Some(Self {
            page: hash_of((shown, chosen)),
            rows: rows.collect(),
            at,
            is_cut,
        })
    }

    /// The rows from after start to before end in the document of a row.
    fn between(&self, row: usize, start: usize, end: usize) -> Vec<usize> {
        let document = self.rows[row].document;
        let range = start..end.max(start);
        range
            .filter(|&other| self.rows[other].document == document)
            .collect()
    }

    /// The headings above a row, each of a higher rank than the one below it.
    fn headings_above(&self, index: usize) -> Vec<usize> {
        let mut rank = u64::MAX;
        let mut above = self.between(index, 0, index);
        above.reverse();
        above.retain(|&row| {
            let is_above = self.rows[row]
                .heading_level()
                .is_some_and(|level| level < rank);
            if is_above {
                rank = self.rows[row].heading_level().unwrap_or(rank);
            }
            is_above
        });
        above
    }

    fn identity(&self, node: &Node) -> Option<Identity> {
        let index = *self.at.get(node)?;
        let target = &self.rows[index];
        if target.document.1 {
            return Some(Identity::Page);
        }
        let same = self.between(index, 0, self.rows.len());
        let twins: Vec<usize> = same
            .iter()
            .copied()
            .filter(|&row| self.rows[row].label == target.label)
            .collect();
        let place = same.partition_point(|&row| row < index);
        let own: Vec<usize>;
        let mut around: Vec<usize>;
        if twins.len() == 1 {
            let end = same.len().min(place + 1 + MAX_SIDE_ROWS);
            if self.is_cut && end == same.len() {
                return Some(Identity::Page);
            }
            own = Vec::new();
            around = same[place.saturating_sub(MAX_SIDE_ROWS)..end].to_vec();
        } else {
            let gaps = twins
                .windows(2)
                .map(|pair| self.between(index, pair[0] + 1, pair[1]).len());
            let (least, most) = gaps.fold((usize::MAX, 0), |(least, most), gap| {
                (least.min(gap), most.max(gap))
            });
            // What a twin has on each side: up to the next one, and as far as others reach at either end of the list.
            let side = |twin: usize, after: bool| {
                let at = twins.partition_point(|&row| row < twin);
                match (
                    after,
                    at.checked_sub(1).map(|at| twins[at]),
                    twins.get(at + 1),
                ) {
                    (false, Some(before), _) => self.between(index, before + 1, twin),
                    (true, _, Some(&next)) => self.between(index, twin + 1, next),
                    (false, None, _) => {
                        let above = self.between(index, 0, twin);
                        above[above.len().saturating_sub(least)..].to_vec()
                    }
                    (true, _, None) => {
                        let below = self.between(index, twin + 1, self.rows.len());
                        below[..below.len().min(most)].to_vec()
                    }
                }
            };
            let words = |rows: &[usize]| {
                rows.iter()
                    .map(|&row| self.rows[row].words)
                    .collect::<Vec<_>>()
            };
            for after in [false, true] {
                let side_words = words(&side(index, after));
                let is_like =
                    |&&twin: &&usize| twin != index && words(&side(twin, after)) == side_words;
                if twins.iter().any(|twin| is_like(&twin)) {
                    return Some(Identity::Page);
                }
            }
            if self.is_cut && twins.last() == Some(&index) {
                return Some(Identity::Page);
            }
            own = [side(index, false), side(index, true)].concat();
            // The title of the whole list stands above its first row.
            around = self.between(index, 0, twins[0]);
        }
        around.extend(self.headings_above(index));
        let parents = std::iter::successors(target.parent, |&row| self.rows[row].parent);
        around.extend(parents.take(MAX_NESTING));
        // Where a document stands in the one around it is not known, so all others count.
        around
            .extend((0..self.rows.len()).filter(|&row| self.rows[row].document != target.document));
        around.sort_unstable();
        around.dedup();
        if [index]
            .iter()
            .chain(&own)
            .chain(&around)
            .any(|&row| self.rows[row].is_opaque)
        {
            return Some(Identity::Page);
        }
        let own = own.iter().chain([&index]).map(|&at| {
            let row = &self.rows[at];
            (
                at.cmp(&index),
                row.words,
                (twins.len() > 1).then(|| &row.element["field"]),
            )
        });
        around.retain(|&at| at != index);
        let calm = around
            .iter()
            .map(|&at| (at < index, self.rows[at].calm_words));
        Some(Identity::Local {
            words: hash_of((self.page, own.collect::<Vec<_>>(), calm.collect::<Vec<_>>())),
            times: around
                .iter()
                .flat_map(|&at| &self.rows[at].times)
                .copied()
                .collect(),
            is_disabled: has_state(target.element, &["disabled"]),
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
            read_at: Instant::now(),
            places: Arc::new(places(page)),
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
    let (request, signature_then, read_at, places_then, targets) = {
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
            targets.push((node, *generation, seen.clone()));
        }
        let places = guard.places.clone();
        (
            guard.request.clone(),
            guard.signature,
            guard.read_at,
            places,
            targets,
        )
    };
    let live = send_and_unwrap(port, thread, (*request).clone(), deadline, false)
        .await
        .map_err(|(error, _)| error)?;
    let is_changed: Vec<bool> = if signature(&live.value) == signature_then {
        vec![false; targets.len()]
    } else {
        let is_cut = live.truncated || live.value["truncated"] == true;
        let page = Surroundings::read(&live.value, &request, is_cut);
        let places_now = places(&live.value);
        let passed = read_at.elapsed().as_secs();
        let is_same = |node: &Node, seen: &Identity| {
            let now = page.as_ref().and_then(|page| page.identity(node));
            now.is_some_and(|now| seen.holds(&now, passed))
                && !moved_alone(node, &places_then, &places_now)
        };
        targets
            .iter()
            .map(|(node, _, seen)| !is_same(node, seen))
            .collect()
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
    // Another call may have found one of them changed meanwhile.
    let is_issued = |(node, generation, _): &(Node, u64, Identity)| {
        guard
            .issued
            .get(node)
            .is_some_and(|(known, _)| known == generation)
    };
    if !is_changed.contains(&true) && targets.iter().all(is_issued) {
        return Ok(());
    }
    for ((node, ..), _) in targets
        .iter()
        .zip(&is_changed)
        .filter(|(_, changed)| **changed)
    {
        guard.issued.remove(node);
    }
    // A delta would leave out a row whose own words are the same, and with it the fresh handle.
    snapshot.truncated = true;
    Err(stale())
}
