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
    const targets = new Set<Element>();
    for (const record of records) {
      const nodes = record.type === "childList" ? record.addedNodes : [record.target];
      for (const node of nodes) {
        visit();
        const el = node instanceof Element ? node : node.parentElement;
        if (!el?.isConnected || targets.has(el) || page.isSkippedElement(el)) continue;
        targets.add(el);
        addTree(targets, el);
      }
    }
    reader.look(targets);
  }

  function inspectText(root: Document | ShadowRoot) {
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    const runs = new Map<Node | null, Text[]>(), changed = new Set<Node | null>();
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      visit();
      const text = node as Text;
      if (!text.data.trim() || (text.parentElement && page.isSkippedElement(text.parentElement))) continue;
      const block = page.blockContainerOf(text);
      if (blocks.has(text) && blocks.get(text) !== block) changed.add(block);
      blocks.set(text, block);
      const run = runs.get(block) ?? [];
      run.push(text);
      runs.set(block, run);
    }
    for (const block of changed) for (const text of runs.get(block) ?? []) page.maskText(text);
  }

  function look(reader: GeneratedText, full: boolean) {
    remaining = full ? Infinity : limit;
    // A bare :hover matches only links in Chromium's quirks mode.
    const hovered = [...page.roots].flatMap<Node>(root => [root, ...root.querySelectorAll(":is(*):hover, :modal, :popover-open")]);
    const changed = hovered.length !== previous.length || hovered.some((el, i) => previous[i] !== el);
    previous = hovered;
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
    for (const el of animating) if (el.isConnected) targets.add(el);
    animating = new Set();
    for (const root of page.roots) {
      for (const animation of root.getAnimations()) {
        visit();
        const target = (animation.effect as KeyframeEffect | null)?.target;
        if (target) animating.add(target);
      }
    }
    for (const el of animating) targets.add(el);
    if (targets.size) reader.look(targets);
  }
  return { look, mutations, visit, track: (host: Element) => generatedHosts.add(host) };
}
