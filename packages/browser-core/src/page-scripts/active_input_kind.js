(function(args, node) {
  function holdsFocus(el) {
    if (el && el.nodeType === 3) el = el.parentElement;
    if (!el || !el.isConnected || !el.ownerDocument?.defaultView) return false;
    var label = el.closest("label");
    if (label && label.control && !el.matches("input,textarea,select,button,a[href],[tabindex],[contenteditable]")) el = label.control;
    var root = el.getRootNode();
    var active = root.activeElement;
    if (!active || (active === el.ownerDocument.body && !active.matches(":focus"))) return false;

    // A frame can remember its active field after the outer page took the focus back.
    for (;;) {
      var owner = root.nodeType === 11 ? root.host : root.defaultView?.frameElement;
      if (!owner) {
        if (!root.defaultView || (root.defaultView !== root.defaultView.top && !root.hasFocus())) return false;
        break;
      }
      root = owner.getRootNode();
      if (root.activeElement !== owner) return false;
    }
    if (active === el && !el.shadowRoot?.activeElement) return true;
    if (el.isContentEditable) return active.isContentEditable && (active.contains(el) || el.contains(active));
    if (el.matches("input,textarea,select,button,a[href],[tabindex]")) return false;
    if (active === el) {
      el = el.shadowRoot;
      active = el.activeElement;
    } else if (active.contains(el)) return active.matches("button,a[href],summary,[tabindex]");
    if (!el.contains(active)) return false;
    // A wrapper can stand for its one field. Focus in a sibling search box does not belong to an editor.
    var fields = el.querySelectorAll('input:not([type=hidden]),textarea,select,button,[contenteditable]:not([contenteditable=false])');
    return fields.length === 1 && fields[0] === active;
  }

  if (node || args) {
    var ref = node || globalThis.__goat2_isolated_reg__?.idToEl.get(args.backendNodeId);
    var target = ref instanceof WeakRef ? ref.deref() : ref;
    if (!holdsFocus(target)) return null;
  }
  var e = document.activeElement;
  for (var depth = 0; e && depth < 32; depth += 1) {
    var inner = e.shadowRoot?.activeElement || e.contentDocument?.activeElement;
    if (!inner) break;
    e = inner;
  }
  if (e?.isContentEditable || e?.closest(".ProseMirror,.monaco-editor,.cm-editor,.ace_editor,.CodeMirror,[data-lexical-editor],[data-slate-editor],.DraftEditor-root,.ql-editor")) return "rich";
  return e?.tagName === "TEXTAREA" ? "textarea" : "input";
})
