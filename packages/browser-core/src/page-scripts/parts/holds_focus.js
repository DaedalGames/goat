(function(el) {
  if (el && el.nodeType === 3) el = el.parentElement;
  if (!el || !el.isConnected || !el.ownerDocument?.defaultView) return false;
  var label = el.closest("label");
  if (label && label.control && !el.matches("input,textarea,select,button,a[href],[tabindex],[contenteditable]")) el = label.control;
  var root = el.getRootNode();
  var active = root.activeElement;
  if (!active || active === el.ownerDocument.body && !active.matches(":focus")) return false;

  // A frame can remember its active field after the outer page took the focus back.
  for (;;) {
    var owner = root.host || root.defaultView?.frameElement;
    if (!owner) {
      if (!root.defaultView || root.defaultView !== root.defaultView.top && !root.hasFocus()) return false;
      break;
    }
    root = owner.getRootNode();
    if (root.activeElement !== owner) return false;
  }
  if (active === el) return true;
  if (el.isContentEditable) return active.isContentEditable && (active.contains(el) || el.contains(active));
  if (el.matches("input,textarea,select,button,a[href],[tabindex]")) return false;
  if (active.contains(el)) return active.matches("button,a[href],summary,[tabindex]");
  if (!el.contains(active)) return false;
  // A wrapper can stand for its one field. Focus in a sibling search box does not belong to an editor.
  var fields = el.querySelectorAll('input:not([type=hidden]),textarea,select,[contenteditable]:not([contenteditable=false])');
  return fields.length === 1 && fields[0] === active;
})
