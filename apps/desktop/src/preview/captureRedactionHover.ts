import type { GeneratedText } from "./captureRedactionGenerated.ts";

interface RecordingPage {
  readonly roots: ReadonlySet<Document | ShadowRoot>;
  readonly blockContainerOf: (node: Node) => Node | null;
  readonly isSkippedElement: (element: Element) => boolean;
  readonly maskText: (node: Node) => void;
}

// Runs in Chromium's isolated world. A hover selector can change the content of
// an unrelated element, even in another tree via :host or a custom property.
export function captureRedactionHover(page: RecordingPage) {
  const blocks = new WeakMap<Text, Node | null>();
  const generatedHosts = new Set<Element>();
  let previous: Node[] = [], animating = new Set<Element>();
  // Exhaustion covers the frame until the host can perform its full check.
  const limit = 4_096;
  let remaining = Infinity;
  function visit() {
    if (--remaining < 0) throw new Error("Recording needs a full text check");
  }

  function addTree(targets: Set<Element>, root: Node) {
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT);
    for (let el = walker.nextNode(); el; el = walker.nextNode()) {
      visit();
      targets.add(el as Element);
    }
  }

  function mutations(reader: GeneratedText, records: ReadonlyArray<MutationRecord>) {
    remaining = limit;
    const targets = new Set<Element>(), restyled = new Set<Element>();
    for (const record of records) {
      const nodes = record.type === "childList" ? record.addedNodes : [record.target];
      for (const node of nodes) {
        visit();
        const el = node instanceof Element ? node : node.parentElement;
        if (!el?.isConnected || page.isSkippedElement(el)) continue;
        if (record.type === "attributes") restyled.add(el);
        if (targets.has(el)) continue;
        targets.add(el);
        addTree(targets, el);
      }
    }
    inspectRegrouped(restyled);
    reader.look(targets);
  }

  function* textBlocks(root: Node) {
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      visit();
      const text = node as Text;
      if (!text.data.trim() || (text.parentElement && page.isSkippedElement(text.parentElement))) continue;
      const block = page.blockContainerOf(text);
      yield { text, block, moved: blocks.has(text) && blocks.get(text) !== block };
    }
  }

  function inspectText(root: Node) {
    const runs = new Map<Node | null, Text[]>(), changed = new Set<Node | null>();
    for (const { text, block, moved } of textBlocks(root)) {
      if (moved) changed.add(block);
      const run = runs.get(block) ?? [];
      run.push(text);
      runs.set(block, run);
    }
    for (const block of changed) for (const text of runs.get(block) ?? []) page.maskText(text);
    // A scan that ran out of budget must leave the previous grouping for recovery to check.
    for (const [block, run] of runs) for (const text of run) blocks.set(text, block);
  }

  // Look outside an animated or restyled subtree only when a text run actually changed.
  function inspectRegrouped(elements: Iterable<Element>) {
    const regrouped = new Set<Node>();
    for (const el of elements) {
      const root = el.getRootNode();
      if (!el.isConnected || regrouped.has(root)) continue;
      for (const { moved } of textBlocks(el)) if (moved) { regrouped.add(root); break; }
    }
    for (const root of regrouped) inspectText(root);
  }

  function animationTargets() {
    const targets = new Set<Element>();
    for (const root of page.roots) {
      for (const animation of root.getAnimations()) {
        visit();
        const target = (animation.effect as KeyframeEffect | null)?.target;
        if (target) targets.add(target);
      }
    }
    return targets;
  }

  function look(reader: GeneratedText, full: boolean) {
    remaining = full ? Infinity : limit;
    // A bare :hover matches only links in Chromium's quirks mode.
    const hovered = [...page.roots].flatMap<Node>(root => [root, ...root.querySelectorAll(":is(*):hover, :modal, :popover-open")]);
    const changed = hovered.length !== previous.length || hovered.some((el, i) => previous[i] !== el);
    previous = hovered;
    const prior = animating;
    animating = animationTargets();
    const targets = new Set<Element>();
    if (full || changed) {
      generatedHosts.clear();
      for (const root of page.roots) {
        if (!full) addTree(targets, root);
        inspectText(root);
      }
      reader.look(full ? undefined : targets);
      return;
    }
    // A fade may start long after the pointer stopped or finish after it left.
    // Keep the last animation targets through the frame in which they finish.
    for (const el of generatedHosts) {
      visit();
      if (!el.isConnected) generatedHosts.delete(el);
      else targets.add(el);
    }
    const moving = new Set([...prior, ...animating]);
    inspectRegrouped(moving);
    for (const el of moving) if (el.isConnected) targets.add(el);
    if (targets.size) reader.look(targets);
  }
  return { look, mutations, visit, track: (host: Element) => generatedHosts.add(host) };
}
