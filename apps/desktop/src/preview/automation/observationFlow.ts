// How a page reads as text: the line, link, list item, table cell and region each text is in, in the order a person reads
// them. Worked out from a snapshot, without page script: it lists the nodes as they are shown, what is slotted inside its
// slot. Only numbers and fixed words go along with a text.
import type { ObservedElement } from "./Observation.ts";

export interface ReadFlow {
  readonly block: number;
  /** The block of the page it stands in. The items of a row share theirs. */
  readonly box?: number;
  /** What stood before the text in its line: 1 for space the page has, 2 for the edge of a box. */
  readonly gap?: 1 | 2;
  readonly region?: "main" | "live" | "side";
  readonly link?: number;
  readonly item?: number;
  readonly depth?: number;
  readonly ordinal?: number;
  readonly table?: number;
  readonly row?: number;
  readonly col?: number;
  readonly pre?: number;
}

type Row = ObservedElement & { readonly sensitive?: boolean };

export interface ReadDocument {
  readonly url: string;
  readonly count: number;
  readonly parentOf: (node: number) => number;
  readonly typeOf: (node: number) => number | undefined;
  readonly tagOf: (node: number) => string;
  readonly attrsOf: (node: number) => Readonly<Record<string, string>>;
  readonly textOf: (node: number) => string;
  /** A computed style, or "" where the node has no box of its own. */
  readonly styleOf: (node: number, name: "display" | "opacity" | "visibility") => string;
  /** What an observation takes from a node itself. */
  readonly rowOf: (node: number) => Row | undefined;
  /** What it takes from the document inside a frame. */
  readonly insideOf: (node: number) => ReadonlyArray<Row>;
}

const ROLES: Readonly<Record<string, string>> = {
  UL: "list", OL: "list", MENU: "list", LI: "listitem", TABLE: "table", TR: "row", TD: "cell", TH: "columnheader",
  H1: "heading", H2: "heading", H3: "heading", H4: "heading", H5: "heading", H6: "heading",
};
const CELLS = /^(?:cell|gridcell|columnheader|rowheader)$/;
const LIVE = /^(?:alert|alertdialog|dialog|status)$/;
const SECTIONS = /^(?:ARTICLE|ASIDE|MAIN|NAV|SECTION)$/;
/** A page chooses the number of a list item, so a long one could be a secret. */
const MAX_ORDINAL = 99_999;
const isBlank = (text: string | undefined) => text === undefined || text.trim() === "";

interface Place extends Omit<ReadFlow, "block" | "gap"> {
  readonly level?: number;
  readonly href?: string;
  readonly count?: { n: number } | undefined;
  readonly cells?: { n: number };
  readonly flex?: boolean;
  readonly clear?: boolean;
  readonly sectioned?: boolean;
}

/** The rows of a document that say something, in reading order and with their place. A row that is left out for its
 * content comes along without one. */
export function rowsInReadingOrder(doc: ReadDocument): Row[] {
  const rows: Row[] = [];
  let block = 1, ids = 0, said = 0;
  let gap: 1 | 2 | undefined;
  let broke = false;
  const hasBox = new Uint8Array(doc.count);
  const children: number[][] = Array.from({ length: doc.count }, () => []);
  const childrenOf = (node: number): ReadonlyArray<number> => children[node] ?? [];
  for (let node = doc.count - 1; node >= 0; node--) {
    if (doc.styleOf(node, "display") !== "" || doc.textOf(node) !== "") hasBox[node] = 1;
    const parent = doc.parentOf(node);
    // The page's own marks, as those of a list, are no text of it.
    if (!hasBox[node] || parent < 0 || doc.tagOf(node).startsWith("::")) continue;
    hasBox[parent] = 1;
    children[parent]?.push(node);
  }
  const isDataTable = (table: number): boolean => {
    let widest = 0, lines = 0;
    const open: number[] = [...childrenOf(table)];
    for (let node = open.pop(); node !== undefined; node = open.pop()) {
      const tag = doc.typeOf(node) === 1 ? doc.tagOf(node) : "";
      if (tag === "TABLE") return false;
      if (tag === "TH" || tag === "CAPTION") widest = lines = 2;
      if (tag === "TR") {
        lines += 1;
        widest = Math.max(widest, childrenOf(node).filter((cell) => doc.typeOf(cell) === 1).length);
      }
      open.push(...childrenOf(node));
    }
    return lines > 1 && widest > 1;
  };
  const enter = (node: number, now: Place, tag: string, role: string): Place => {
    const attrs = doc.attrsOf(node);
    const next: { -readonly [K in keyof Place]: Place[K] } = { ...now };
    if (doc.styleOf(node, "opacity") === "0") next.clear = true;
    if (SECTIONS.test(tag)) next.sectioned = true;
    if (tag === "MAIN" || role === "main") next.region = "main";
    else if (now.region !== "main" && now.region !== "live") {
      if (tag === "DIALOG" || LIVE.test(role)) next.region = "live";
      else if (tag === "NAV" || role === "navigation" || role === "contentinfo" || (tag === "FOOTER" && !now.sectioned)) next.region ??= "side";
    }
    if (tag === "PRE") next.pre = ids += 1;
    if (tag === "A" && attrs["href"]) {
      next.href = URL.canParse(attrs["href"], doc.url) ? new URL(attrs["href"], doc.url).href : attrs["href"];
      next.link = ids += 1;
    }
    if (role === "heading") next.level = Number(/^H[1-6]$/.test(tag) ? tag.slice(1) : attrs["aria-level"]) || 2;
    if (role === "list") next.count = tag === "OL" ? { n: Number.parseInt(attrs["start"] ?? "1", 10) - 1 || 0 } : undefined;
    if (role === "listitem") {
      next.item = ids += 1;
      next.depth = (now.depth ?? 0) + 1;
      delete next.ordinal;
      if (now.count) {
        now.count.n = Number.parseInt(attrs["value"] ?? "", 10) || now.count.n + 1;
        if (now.count.n >= 0 && now.count.n <= MAX_ORDINAL) next.ordinal = now.count.n;
      }
    }
    if (tag === "TABLE" && role === "table" ? isDataTable(node) : /^(?:table|grid|treegrid)$/.test(role)) next.table = ids += 1;
    if (next.table !== undefined && role === "row") {
      next.row = ids += 1;
      next.cells = { n: 0 };
    } else if (next.table !== undefined && now.cells && CELLS.test(role)) {
      next.col = now.cells.n;
      now.cells.n += Math.min(Number.parseInt(attrs["colspan"] ?? "1", 10) || 1, 64);
    }
    return next;
  };
  const place = (row: Row, { level, href, count: _count, cells: _cells, flex: _flex, clear: _clear, sectioned: _sectioned, ...at }: Place, words: Partial<Row>): void => {
    const { name: _name, text: _text, href: _href, level: _level, ...rest } = row;
    rows.push({ ...rest, ...words, ...(level !== undefined ? { level } : {}), ...(href !== undefined ? { href } : {}), flow: { ...at, block, ...(gap ? { gap } : {}) } });
    said += 1;
  };
  type Step = { readonly node: number; readonly at: Place; readonly leave?: () => void };
  const open: Step[] = [{ node: 0, at: {} }];
  for (let step = open.pop(); step; step = open.pop()) {
    if (step.leave) {
      step.leave();
      continue;
    }
    const { node, at } = step;
    const own = doc.rowOf(node);
    if (doc.typeOf(node) === 3) {
      const text = doc.textOf(node);
      if (at.clear || text === "" || doc.styleOf(node, "visibility") === "hidden") continue;
      if (at.pre === undefined && isBlank(text)) {
        if (!broke) gap ??= 1;
        continue;
      }
      if (own) place(own, at, { text: own.text ?? "" });
      if (own) [gap, broke] = [undefined, false];
      continue;
    }
    const isElement = doc.typeOf(node) === 1;
    const tag = isElement ? doc.tagOf(node) : "";
    const role = isElement ? ((doc.attrsOf(node)["role"] ?? "").trim().toLowerCase().split(/\s+/)[0] || ROLES[tag] || "") : "";
    const display = isElement ? doc.styleOf(node, "display") : "";
    const inline = display === "" || /^(?:inline|contents|ruby)/.test(display);
    const breaks = tag === "BR" || tag === "IFRAME" || role === "heading" || role === "listitem" || !inline;
    const edge = (): void => {
      if (breaks) block += 1;
      broke ||= breaks;
      if (display.startsWith("inline-")) gap ??= 2;
    };
    edge();
    const entered = isElement ? enter(node, at, tag, role) : at;
    const flex = display === "" ? at.flex : /flex|grid/.test(display);
    const inside: Place = { ...entered, ...(!inline && !at.flex ? { box: (ids += 1) } : {}), ...(flex === undefined ? {} : { flex }) };
    const before = said;
    if (own && (own.omitted !== undefined || own.sensitive)) rows.push(own);
    else if (own?.field && own.name) {
      place(own, inside, { name: own.name });
      [gap, broke] = [undefined, false];
    }
    const { region } = inside;
    for (const row of doc.insideOf(node)) rows.push(row.flow && region ? { ...row, flow: { region, ...row.flow } } : row);
    const leave = (): void => {
      // A picture, an icon button or a box with a label reads as its name.
      if (said === before && !inside.clear && own?.name && own.omitted === undefined && !own.sensitive) place(own, inside, { name: own.name });
      edge();
    };
    open.push({ node, at, leave });
    for (const child of childrenOf(node)) open.push({ node: child, at: inside });
  }
  return rows;
}
