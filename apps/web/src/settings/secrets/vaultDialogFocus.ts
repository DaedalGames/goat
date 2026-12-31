import { attachModalFocusTrap } from "../../ui-state/modalFocusTrap.ts";

/** Keeps the focus inside an open dialog, starting in its first field. The returned function gives it back. */
export function holdDialogFocus(frame: HTMLElement | null): () => void {
  if (!frame) return () => {};
  const release = attachModalFocusTrap(frame);
  frame.querySelector("input")?.focus();
  return release;
}
