import { useRef, useState, useSyncExternalStore } from "react";
import { useOptionalHostClient } from "../../host/HostProvider.tsx";
import { HostErrorText } from "../../i18n/HostErrorText.tsx";
import { useWebT } from "../../i18n/index.ts";
import { useProtectedSecret } from "../../lib/useProtectedSecret.ts";
import { visibleInterval } from "../../lib/visibleInterval.ts";
import { INK, MUTED, text } from "../../providers/ui.tsx";
import { MONO_TEXT } from "../projects/styles.tsx";
import { readCode } from "./vaultReads.ts";

const everySecond = (onChange: () => void) => visibleInterval(onChange, 1000);
const never = () => () => {};

/** The sign-in code of an entry. It goes away when it ends or the window loses the focus, and a new one takes another click. */
export function SecretCode({ id }: { readonly id: string }) {
  const webT = useWebT();
  const client = useOptionalHostClient();
  const guard = useProtectedSecret();
  // The code stands in the page only, never in component state.
  const codeRef = useRef("");
  const [until, setUntil] = useState(0);
  const [busy, setBusy] = useState(false);
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const seconds = useSyncExternalStore(guard.revealed ? everySecond : never, () => Math.max(0, Math.ceil((until - Date.now()) / 1000)));
  const [attach] = useState(() => (element: HTMLElement | null) => {
    if (!element) return;
    element.textContent = codeRef.current;
    return () => {
      element.textContent = "";
      codeRef.current = "";
    };
  });

  const show = async () => {
    guard.mask();
    setBusy(true);
    setCopied(false);
    setError(null);
    const result = await readCode(client, id);
    setBusy(false);
    if (!result.ok) return setError(result.message);
    codeRef.current = result.value.code;
    setUntil(result.value.until);
    guard.toggleReveal();
  };

  return (
    <div data-secret-code={id} style={{ alignItems: "center", display: "flex", flexWrap: "wrap", gap: 8 }}>
      {guard.revealed && seconds > 0 ? (
        <>
          <span ref={attach} data-secret-code-value="" style={{ ...text(15, INK, 600), ...MONO_TEXT, letterSpacing: "0.12em" }} />
          <span role="timer" style={{ ...text(12, MUTED), fontVariantNumeric: "tabular-nums" }}>{webT("settings.secrets.code.left", { seconds })}</span>
          <button type="button" data-secret-btn="secondary" className="goat2-vault-quiet" onClick={() => void guard.copyProtectedValue(codeRef.current).then(setCopied)}>
            {webT(copied ? "settings.secrets.code.copied" : "settings.secrets.code.copy")}
          </button>
        </>
      ) : (
        <button type="button" data-secret-btn="secondary" className="goat2-vault-quiet" disabled={busy || !guard.armed} onClick={() => void show()}>
          {webT("settings.secrets.code.show")}
        </button>
      )}
      {error ? <span role="alert" style={text(12, "var(--goat2-danger, #D83A3A)")}><HostErrorText message={error} /></span> : null}
    </div>
  );
}
