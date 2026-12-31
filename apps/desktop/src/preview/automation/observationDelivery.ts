// What of a page an observation delivers. The whole page is masked first: a secret split over elements is only
// recognised while all of them are there.
import { DEFAULT_OBSERVATION_LIMITS, finalizeObservation, joinedHits, TRUNCATION_MARKER, type Observation, type ObservationDraft, type ObservationLimits, type ObservationMasking, type ObservedElement } from "./Observation.ts";
import { MAX_DRAFT_ELEMENTS, type DomSnapshot } from "./ObservationDraftBuilder.ts";

const INTERACTIVE_ROLES: ReadonlySet<string> = new Set([
  "button",
  "link",
  "textbox",
  "searchbox",
  "combobox",
  "checkbox",
  "radio",
  "switch",
  "slider",
  "spinbutton",
  "tab",
  "menuitem",
  "menuitemcheckbox",
  "menuitemradio",
  "option",
  "treeitem",
  "gridcell",
]);

const EVERYTHING: ObservationLimits = {
  ...DEFAULT_OBSERVATION_LIMITS,
  maxElements: Infinity,
  maxFrames: Infinity,
  maxSelected: Infinity,
  maxTextChars: Infinity,
};

export interface ObservationFilter {
  /** The nodes of the page's own document that a scope holds. */
  readonly scope?: ReadonlySet<number> | undefined;
  readonly interactiveOnly?: boolean | undefined;
  readonly fullPage?: boolean | undefined;
  /** For read_page: the texts in reading order, without navigation and footer unless a scope asks for them. */
  readonly read?: boolean | undefined;
}

const ENDS_IN_WORD = /[\p{L}\p{N}_*.:;,"'-]$/u;
const STARTS_IN_WORD = /^[\p{L}\p{N}_*.-]/u;
const HEADER = /^\s*(?:(?:set-)?cookie|authorization|proxy-)/i;
/** The lengths of the secrets that no letter or digit may follow: card numbers and one kind of key. Both hold digits. */
const [MIN_CLOSED_SECRET, MAX_CLOSED_SECRET] = [13, 64];
/** How many edges of lines and boxes a secret is looked for across. */
const MAX_PLACES = 6;
/** How far a search goes at first. It goes further where it ends inside a secret, or where a rule needs more to match. */
const FIRST_REACH = 256;
const NEEDS_MORE = /eyJ|g2s1\.|:\/\//;
/** More of one text than a read delivers. */
const MAX_SEARCHED = 120_000;
type Between = "" | " " | ((next: number) => string);

/** Whether texts count up, as the days of a month and the links to more pages do. The digits of a card never do. */
const countsUp = (texts: ReadonlyArray<string>): boolean =>
  texts.length > 1 && texts.every((text, at) => /^\s*\d{1,9}\s*$/.test(text) && (at === 0 || Number(text) === Number(texts[at - 1]) + 1 || (Number(texts[at - 1]) >= 28 && Number(text) === 1)));

/** The raw texts of a read, searched for secrets that a page has split over them. */
class SplitSearch {
  readonly hidden = new Set<number>();
  // Bounds the work a page can ask for: what is not searched any more is hidden.
  private left = 12_000_000;
  private readonly alone = new Map<number, boolean>();
  private readonly texts: ReadonlyArray<ObservedElement>;
  private readonly values: ReadonlyArray<string>;
  private readonly masking: ObservationMasking;

  constructor(texts: ReadonlyArray<ObservedElement>, masking: ObservationMasking) {
    this.texts = texts;
    this.values = texts.map((el) => (el.text ?? el.name ?? "").slice(0, MAX_SEARCHED));
    this.masking = masking;
  }

  get spent(): boolean {
    return this.left <= 0;
  }

  private readonly mask = (text: string): string => this.masking.redactText(this.masking.maskDynamic(text));

  private isEdge(next: number): boolean {
    const [a, b] = [this.texts[next - 1], this.texts[next]];
    return a?.frameId !== b?.frameId || a?.flow?.block !== b?.flow?.block;
  }

  private inLine(next: number): string {
    return this.texts[next]?.flow?.gap !== undefined || this.texts[next - 1]?.text === undefined || this.texts[next]?.text === undefined ? " " : "";
  }

  /** An edge of a line or box, which can stand for a space in a secret or for nothing. */
  private isOpen(next: number): boolean {
    return this.isEdge(next) || this.texts[next]?.flow?.gap === 2;
  }

  private readonly tight = (next: number): string => (this.isOpen(next) ? "" : this.inLine(next));

  private shown(edge: string): (next: number) => string {
    return (next) => (this.isEdge(next) ? edge : this.inLine(next));
  }

  /** Whether a secret can go on from one text to another: in the same line, box, table cell or code block. */
  private goesOn(from: number, to: number): boolean {
    const [a, b] = [this.texts[from], this.texts[to]];
    const shares = (part: "block" | "pre" | "box" | "row") => a?.flow?.[part] !== undefined && a.flow[part] === b?.flow?.[part];
    return a?.frameId === b?.frameId && (shares("block") || shares("pre") || shares("box") || (shares("row") && a?.flow?.col === b?.flow?.col));
  }

  private isFoundAlone(at: number): boolean {
    const known = this.alone.get(at) ?? this.mask(this.values[at] ?? "") !== this.values[at];
    this.alone.set(at, known);
    return known;
  }

  /** The texts as one way of reading them puts them. */
  private partOf(from: number, to: number, between: Between): string[] {
    // Space at the start or end of a line shows nowhere, and without space between the texts none may be left.
    return this.values.slice(from, to).map((value, at) => {
      const start = typeof between === "string" || this.isEdge(from + at), end = typeof between === "string" || this.isEdge(from + at + 1);
      return start && end ? value.trim() : start ? value.trimStart() : end ? value.trimEnd() : value;
    });
  }

  /** Hides what the texts hold together. Returns whether the last of them holds a part of it. */
  private search(from: number, to: number, ways: ReadonlyArray<Between>): boolean {
    if (to - from < 2) return false;
    let atEnd = false;
    const searched = new Set<string>();
    for (const between of ways) {
      const part = this.partOf(from, to, between);
      const joined = part.map((value, at) => (at === 0 ? "" : typeof between === "string" ? between : between(from + at)) + value).join("");
      if (searched.has(joined)) continue;
      searched.add(joined);
      this.left -= joined.length + 20;
      if (this.spent) return false;
      const hits = joinedHits(part, typeof between === "string" ? between : (next) => between(from + next), this.mask, this.masking.replacement);
      atEnd ||= hits.includes(part.length - 1);
      // What one text holds whole is masked in place, and its other words stay.
      if ((hits.length === 1 && this.isFoundAlone(from + (hits[0] as number))) || countsUp(hits.map((hit) => part[hit] ?? ""))) continue;
      for (const hit of hits) this.hidden.add(from + hit);
    }
    return atEnd;
  }

  private searchFrom(at: number, isFirst: boolean): void {
    const { texts, values } = this;
    const isCode = texts[at]?.flow?.pre !== undefined;
    let reach = isFirst ? MAX_SEARCHED : FIRST_REACH;
    let to = at + 1, size = values[at]?.length ?? 0;
    const places: number[] = [];
    for (;;) {
      const before = to;
      let more = NEEDS_MORE.test(values[at] ?? "");
      for (; to < texts.length && this.goesOn(at, to) && (to === before || size < reach || (more && size < MAX_SEARCHED)); to++) {
        if (this.isOpen(to)) places.push(to);
        // The lines of a code block are one text.
        if (!isCode && this.isEdge(to) && places.length > MAX_PLACES) break;
        size += values[to]?.length ?? 0;
        more ||= NEEDS_MORE.test(values[to] ?? "");
      }
      const single = places.slice(0, MAX_PLACES)
        // The names of plans and tabs in a row are no credentials: "Basic", "Standard", "Premium".
        .filter((place) => !/\bbasic\s*$/i.test(values[place - 1] ?? ""))
        .map((place) => (next: number) => (next === place ? " " : this.tight(next)));
      const atEnd = this.search(at, to, ["", " ", this.shown(""), this.shown(" "), this.shown("\n"), this.tight, ...single]);
      if (!atEnd || to === before || to >= texts.length || this.spent) return;
      reach = size + Math.max(reach, FIRST_REACH);
    }
  }

  run(): this {
    const { texts, values } = this;
    for (let at = 0; at < texts.length && !this.spent; at++) {
      const isFirst = at === 0 || !this.goesOn(at - 1, at);
      const inWord = !isFirst && ENDS_IN_WORD.test((values[at - 1] ?? "").slice(-20).trimEnd()) && STARTS_IN_WORD.test((values[at] ?? "").trimStart());
      if (isFirst || this.isOpen(at) || inWord || HEADER.test(values[at] ?? "")) this.searchFrom(at, isFirst);
      if (!inWord) continue;
      for (let from = at - 1, size = 0, digits = false; from >= 0 && size < MAX_CLOSED_SECRET && this.goesOn(from, at); from--) {
        size += values[from]?.length ?? 0;
        digits ||= /\d/.test(values[from] ?? "");
        if (digits && size >= MIN_CLOSED_SECRET) this.search(from, at, ["", this.shown(""), this.tight]);
      }
    }
    return this;
  }
}

/** A read puts the pieces of a line next to each other again, which a page may have split a secret into. So the raw texts
 * are searched as they will be shown and with other space between them, from each line on, and from and to each place
 * where a text goes on in the middle of a word: rules find a secret only where a word starts, and some only where it
 * ends. Every text that holds a part of what is found goes. */
function hideSplitSecrets<T extends ObservedElement>(elements: ReadonlyArray<T>, masking: ObservationMasking): { readonly elements: ReadonlyArray<T>; readonly spent: boolean } {
  const texts = elements.filter((el) => el.flow !== undefined && (el.text ?? el.name) !== undefined && el.omitted === undefined);
  const { spent, hidden } = new SplitSearch(texts, masking).run();
  const gone = new Set(texts.filter((_, at) => spent || hidden.has(at)));
  const mark = (el: T): T => ({ ...el, ...(el.text === undefined ? { name: masking.replacement } : { text: masking.replacement }) });
  return { elements: elements.map((el) => (gone.has(el) ? mark(el) : el)), spent };
}

/** The main part of a page that has one with words, and otherwise everything but its navigation and footer. */
function regionsToKeep(elements: ReadonlyArray<ObservedElement>): (el: ObservedElement) => boolean {
  const speaks = (el: ObservedElement) => /[\p{L}\p{N}]/u.test(el.text ?? el.name ?? "");
  const isIn = (el: ObservedElement, ...regions: ReadonlyArray<string | undefined>) => el.flow === undefined || regions.includes(el.flow.region);
  if (elements.some((el) => el.flow?.region === "main" && speaks(el))) return (el) => isIn(el, "main", "live");
  return elements.some((el) => el.flow && el.flow.region !== "side" && speaks(el)) ? (el) => isIn(el, "live", undefined) : () => true;
}

/** A node of the page's own document and everything below it, whether an observation shows it or not. */
export function nodesUnder(snapshot: DomSnapshot, rootBackendNodeId: number | null): ReadonlySet<number> {
  const nodes = snapshot.documents[0]?.nodes;
  const inside = new Set<number>();
  const ids = new Set<number>();
  if (rootBackendNodeId === null) return ids;
  // A snapshot lists a node before its children.
  nodes?.backendNodeId?.forEach((id, node) => {
    if (id !== rootBackendNodeId && !inside.has(nodes.parentIndex?.[node] ?? -1)) return;
    inside.add(node);
    ids.add(id);
  });
  return ids;
}

const isInteractive = (el: ObservedElement): boolean =>
  el.omitted === "sensitive" ||
  INTERACTIVE_ROLES.has(el.role) ||
  el.field !== undefined ||
  el.href !== undefined ||
  (el.states?.some((state) => state === "pointer" || state === "focused") ?? false);

export function maskThenFilter(draft: ObservationDraft, masking: ObservationMasking, limits: ObservationLimits, filter: ObservationFilter): Observation {
  const keyOf = (el: ObservedElement) => el.frameId + ":" + el.backendNodeId;
  const edge = new Set(draft.elements.filter((el) => el.edge).map(keyOf));
  const whole = filter.read ? hideSplitSecrets(draft.elements, masking) : { elements: draft.elements, spent: false };
  // One text can be a whole page, as a log is.
  const runs = filter.read ? { maxRunChars: MAX_SEARCHED } : {};
  const { url, title, dialog, recentAlerts, frames, elements } = finalizeObservation({ ...draft, elements: whole.elements }, masking, { ...EVERYTHING, ...runs });
  const top = draft.frames[0]?.frameId;
  const inPart = filter.read && !filter.scope ? regionsToKeep(elements) : () => true;
  const isKept = (el: ObservedElement): boolean =>
    inPart(el) &&
    !edge.has(keyOf(el)) &&
    (!filter.scope || (el.frameId === top && filter.scope.has(el.backendNodeId))) &&
    (filter.interactiveOnly !== true || isInteractive(el)) &&
    (filter.fullPage !== false || !el.states?.includes("offscreen"));
  // What stood around a text that goes must not be read as one word.
  const kept = elements.flatMap((el, at): ReadonlyArray<ObservedElement> => {
    if (!isKept(el)) return [];
    const before = elements[at - 1];
    return [filter.read && el.text !== undefined && before && !isKept(before) ? { ...el, text: " " + el.text } : el];
  });
  // What the page showed between two halves of a secret can be gone now.
  const together = filter.read && kept.length < elements.length ? hideSplitSecrets(kept, masking) : { elements: kept, spent: false };
  const masked = { ...draft, url, title, ...(dialog ? { dialog } : {}), ...(recentAlerts ? { recentAlerts } : {}), frames, elements: together.elements };
  const own = filter.read ? { ...limits, ...runs, maxElements: limits.maxElements < DEFAULT_OBSERVATION_LIMITS.maxElements ? limits.maxElements : MAX_DRAFT_ELEMENTS } : limits;
  const out = finalizeObservation({ ...masked, omittedCap: (draft.omittedCap ?? 0) + edge.size }, masking, own);
  // Its own limit cuts a text the same way in every read, the shared budget does not.
  const alone = (text: string | undefined, max: number) => (text !== undefined && text.length > max ? text.slice(0, max) + TRUNCATION_MARKER : text);
  const cut = out.elements.findIndex((el, at) => {
    const uncut = together.elements[at];
    return el.backendNodeId !== uncut?.backendNodeId || el.name !== alone(uncut.name, limits.maxNameChars) || el.text !== alone(uncut.text, own.maxRunChars) ||
      el.href !== alone(uncut.href, limits.maxUrlChars) || JSON.stringify(el.field) !== JSON.stringify(uncut.field);
  });
  const isMain = filter.read && !filter.scope && kept.some((el) => el.flow?.region === "main");
  const truncated = out.truncated || whole.spent || together.spent;
  return { ...out, truncated, wholeElements: cut < 0 ? out.elements.length : cut, ...(isMain ? { part: "main" as const } : {}) };
}
