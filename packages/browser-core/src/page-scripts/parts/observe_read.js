  // How a page reads as text: the line, link, list item and table cell each run of text is in. Only ids and flags go
  // along with a text: words anywhere but in text and name are not searched for secrets.
  var reading = opts.read === true;
  var flow = {};
  var lineNow = 1;
  var flowIds = 0;
  // Whether something without words of its own stood between two texts of a line.
  var gap = false;
  var lastPiece = null;
  // Counts the texts and fields read, to tell an element that said nothing.
  var said = 0;
  // The texts right inside one element, where a line break or a box stands between them, with the pieces they went to.
  var directTexts = [];
  // Below the limit of one delivered text.
  var MAX_PIECE = 3000;
  function newFlowId() {
    flowIds += 1;
    return flowIds;
  }
  function regionOf(el, tag) {
    if (frame.depth > 0) return flow.region;
    var role = (el.getAttribute("role") || "").trim().toLowerCase();
    if (tag === "MAIN" || role === "main") return "main";
    if (flow.region === "main" || flow.region === "live") return flow.region;
    // What speaks to the person wherever it stands on the page.
    if (tag === "DIALOG" || /^(?:alert|alertdialog|dialog|status)$/.test(role)) return "live";
    if (flow.region) return flow.region;
    if (tag === "NAV" || role === "navigation" || role === "contentinfo") return "side";
    var around = el.parentElement;
    return tag === "FOOTER" && !(around && around.closest("article, aside, main, nav, section")) ? "side" : undefined;
  }
  // Many pages lay out their columns with a table.
  function isDataTable(el, tag, role) {
    if (tag !== "TABLE") return role === "table" || role === "grid" || role === "treegrid";
    if (role !== "table" || el.querySelector("table")) return false;
    return Boolean(el.querySelector("th, caption")) || (el.rows.length > 1 && el.rows[0].cells.length > 1);
  }
  function enterList(el, tag, role, next) {
    if (role === "list") next.count = tag === "OL" ? { n: el.start - 1 } : null;
    if (role !== "listitem") return;
    next.item = newFlowId();
    next.depth = (flow.depth || 0) + 1;
    next.ordinal = undefined;
    if (!flow.count) return;
    flow.count.n = el.value > 0 ? el.value : flow.count.n + 1;
    next.ordinal = flow.count.n;
  }
  function enterTable(el, tag, role, next) {
    if (isDataTable(el, tag, role)) next.table = newFlowId();
    if (!next.table) return;
    if (role === "row") {
      next.row = newFlowId();
      next.cells = { n: 0 };
    } else if (flow.row && /^(?:cell|gridcell|columnheader|rowheader)$/.test(role)) {
      next.col = flow.cells.n;
      flow.cells.n += Math.min(el.colSpan || 1, 64);
    }
  }
  // Sets the flow for what is inside an element and returns what puts it back, or null when nothing in it shows.
  function enterFlow(el) {
    var style = frame.win.getComputedStyle(el);
    if (!isDisplayed(el, style)) return null;
    var tag = el.tagName.toUpperCase();
    var role = computeRole(el);
    var next = Object.assign({}, flow);
    next.hidden = isHiddenSelf(style);
    next.own = [];
    next.region = regionOf(el, tag);
    if (tag === "PRE") next.pre = newFlowId();
    if (tag === "A" && typeof el.href === "string" && el.href) {
      next.href = el.href;
      next.link = newFlowId();
    }
    if (role === "heading") next.level = Number(/^H[1-6]$/.test(tag) ? tag.slice(1) : el.getAttribute("aria-level")) || 2;
    enterList(el, tag, role, next);
    enterTable(el, tag, role, next);
    var breaks = tag === "BR" || tag === "IFRAME" || role === "heading" || role === "listitem" || !/^(?:inline|contents|ruby)/.test(style.display);
    var spaced = style.display.indexOf("inline-") === 0;
    var before = flow;
    function step() {
      if (breaks) lineNow += 1;
      gap = !breaks && (gap || spaced);
    }
    step();
    flow = next;
    return function () {
      step();
      if (next.own.length > 1) {
        directTexts.push({
          texts: next.own.map(function (own) { return own.text; }),
          ids: next.own.map(function (own) { return own.piece.backendNodeId; })
        });
      }
      flow = before;
    };
  }
  function flowRecord() {
    return {
      block: lineNow, link: flow.link, item: flow.item, depth: flow.depth, ordinal: flow.ordinal, table: flow.table,
      row: flow.row, col: flow.col, pre: flow.pre, region: flow.region
    };
  }
  // The new element for a text, or null when it says nothing or went on with the last one.
  function readPiece(raw) {
    if (flow.hidden || !raw) return null;
    var text = flow.pre ? raw : (gap ? " " : "") + raw.replace(/\s+/g, " ");
    var goesOn =
      opts.join !== false && lastPiece !== null && lastPiece.flow.block === lineNow && lastPiece.flow.link === flow.link &&
      lastPiece.text.length + text.length <= MAX_PIECE;
    if (!goesOn && !flow.pre && !text.trim()) {
      gap = true;
      return null;
    }
    gap = false;
    if (goesOn) {
      lastPiece.text += text;
    } else {
      lastPiece = { role: "text", text: text, flow: flowRecord() };
      if (flow.href) lastPiece.href = flow.href;
      if (flow.level) lastPiece.level = flow.level;
    }
    if (text.trim()) {
      said += 1;
      if (flow.own) flow.own.push({ text: raw, piece: lastPiece });
    }
    return goesOn ? null : lastPiece;
  }
  function readField(entry) {
    entry.flow = flowRecord();
    lastPiece = null;
    said += 1;
  }
  // A page can name a form's field childNodes, and the form answers with that.
  var nativeChildNodes = Object.getOwnPropertyDescriptor(Node.prototype, "childNodes").get;
