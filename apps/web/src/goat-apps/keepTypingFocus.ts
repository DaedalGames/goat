const isText = (element: Element | null) =>
  element instanceof HTMLElement && (element.isContentEditable || element.matches("textarea, input:not([type=button]):not([type=checkbox]):not([type=radio])"));

/**
 * Keeps the keyboard where the person types. A page may ask for the focus whenever it likes, for example when an agent
 * changes it, and one that took a syllable in the middle would break it. So `body`, which holds the page, is inert while
 * the person types in a text field of GOAT, until they move the pointer over the page or press Tab.
 */
export function keepTypingFocus(body: HTMLElement): () => void {
  const controller = new AbortController();
  const listening = { capture: true, signal: controller.signal };
  let isWanted = false;
  const guard = () => { body.inert = !isWanted && isText(document.activeElement); };
  const typed = (event: Event) => {
    isWanted = event instanceof KeyboardEvent && event.key === "Tab";
    guard();
  };
  const moved = ({ clientX, clientY }: MouseEvent) => {
    const { left, right, top, bottom } = body.getBoundingClientRect();
    isWanted = clientX >= left && clientX < right && clientY >= top && clientY < bottom;
    guard();
  };
  guard();
  document.addEventListener("focusin", guard, listening);
  document.addEventListener("focusout", () => setTimeout(guard), listening);
  for (const type of ["keydown", "beforeinput", "compositionstart"]) document.addEventListener(type, typed, listening);
  for (const type of ["pointermove", "pointerdown"] as const) document.addEventListener(type, moved, listening);
  return () => controller.abort();
}
