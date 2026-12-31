// What a guest page's preload and Electron main say to each other about a sign-in. The preload bundles this file on its
// own, so it imports nothing.
export const LOGIN_CAPTURE_CHANNEL = "preview:login-capture";
export const LOGIN_STATE_CHANNEL = "preview:login-state";
export const LOGIN_CONTROL_CHANNEL = "preview:login-control";

/** Attributes and label of a field, never its value. */
export interface LoginFieldHints {
  readonly type: string;
  readonly autocomplete: string;
  readonly name: string;
  readonly id: string;
  readonly label: string;
  readonly inputMode: string;
  readonly maxLength: number;
}

/** A submitted sign-in. The password is empty on a step that asks for the user name only. */
export interface LoginCapture {
  readonly token: string;
  readonly origin: string;
  readonly username: Uint8Array;
  readonly password: Uint8Array;
  readonly usernameField: LoginFieldHints | null;
  readonly passwordField: LoginFieldHints | null;
}

export interface LoginPageState {
  readonly request: number;
  readonly error: boolean;
  readonly loading: boolean;
  /** The visible fields. Every masked one has the type password, and main decides which of those is a one-time code. */
  readonly fields: ReadonlyArray<LoginFieldHints>;
}

export type LoginControl =
  | { readonly type: "arm"; readonly token: string }
  | { readonly type: "disarm" }
  | { readonly type: "probe"; readonly request: number };

/** Installs nothing until main arms the document. No value is kept: a field is read only at the moment of a capture. */
export function installLoginCapture({ ipc, isComposing }: {
  readonly ipc: {
    send(channel: string, message: LoginCapture | LoginPageState): void;
    on(channel: string, listener: (event: unknown, control: LoginControl) => void): unknown;
  };
  readonly isComposing: (event: KeyboardEvent) => boolean;
}): void {
  const SIGN_IN = /(?:sign|log)[\s-]?(?:in|on)\b|\b(?:continue|next|submit)\b|로그인|계속|다음|登录|登入|继续|下一步|ログイン|続ける|次へ|anmelden|einloggen|weiter|connexion|connecter|continuer|suivant|iniciar sesi[oó]n|entrar|acceder|continuar|siguiente|avan[cç]ar|войти|далее/iu;
  const LEAVE = /^\s*(?:[×✕✖x]|close|cancel|dismiss|back|닫기|취소|뒤로|关闭|取消|閉じる|キャンセル|schließen|abbrechen|fermer|annuler|cerrar|cancelar|fechar|закрыть|отмена)\s*$/iu;
  const WRONG = /(?:incorrect|invalid|wrong|not (?:match|recogni[sz]ed)|doesn.t match|try again)|(?:일치하지|올바르지|잘못|틀렸|다시 (?:시도|확인))|(?:错误|不正确)|(?:正しくありません|間違|一致しません)|(?:falsch|ungültig|incorrecte?|invalide|incorrect[ao]|inválid[ao]|невер)/iu;
  const USERNAME = /user|login|e-?mail|account|identifier|아이디|이메일/iu;
  const IGNORED = ["1p-ignore", "lpignore", "bwignore", "bro-ignore"].map((name) => "[data-" + name + ']:not([data-' + name + '="false"])').join();
  const CONTROL = "button, input[type=submit], input[type=image], input[type=button], a[href], [role=button]";
  const ALERTS = "[role=alert], [aria-live=assertive], [class*=error i], [id*=error i]";
  const PRESS_COUNTS_MS = 10_000;
  const FORGET_AFTER_MS = 10_000;
  /** Enter, the click it makes and the submit are one sign-in. */
  const ONE_SIGN_IN_MS = 500;

  let token: string | null = null;
  let installed = false;
  /** The password a person typed and that was not sent yet. */
  let attempt: { readonly field: HTMLInputElement; username: HTMLInputElement | undefined; typedAt: number; pressedAt: number; moved: boolean } | null = null;
  let lastResponseAt = -1;
  let sentAt = -Infinity;
  let check: ReturnType<typeof setTimeout> | undefined;
  let forget: ReturnType<typeof setTimeout> | undefined;
  let signsBefore: ReadonlySet<string> = new Set();
  /** Fields that were masked once. A page that shows the password makes them text fields. */
  const masked = new WeakSet<Element>();
  const roots = new Set<Document | ShadowRoot>([document]);

  const visible = (element: Element): boolean =>
    element.checkVisibility({ opacityProperty: true, visibilityProperty: true }) && element.getClientRects().length > 0;
  const isPassword = (field: HTMLInputElement): boolean => {
    const isMasked = masked.has(field) || field.type === "password" || /\b(?:current|new)-password\b/u.test(field.autocomplete) ||
      !/^(?:none)?$/u.test(getComputedStyle(field).getPropertyValue("-webkit-text-security"));
    if (isMasked) masked.add(field);
    return isMasked;
  };
  const isText = (field: HTMLInputElement): boolean => /^(?:text|email|tel|password)$/u.test(field.type);
  const labelOf = (element: Element): string => {
    const labels = element instanceof HTMLInputElement ? [...(element.labels ?? [])].map((label) => label.textContent) : [element.textContent];
    const named = ["aria-label", "placeholder", "title", "value"].map((name) =>
      name === "value" && !element.matches("input[type=submit], input[type=button]") ? "" : element.getAttribute(name));
    return [...labels, ...named].join(" ").replace(/\s+/gu, " ").trim().slice(0, 200);
  };
  const hintsOf = (field: HTMLInputElement): LoginFieldHints => ({
    type: isPassword(field) ? "password" : field.type, autocomplete: field.getAttribute("autocomplete") ?? "", name: field.name, id: field.id,
    label: labelOf(field), inputMode: field.inputMode, maxLength: field.maxLength,
  });
  const inputsIn = (scope: ParentNode): HTMLInputElement[] => [...scope.querySelectorAll("input")].filter(isText);
  const scopeOf = (element: Element): ParentNode =>
    (element as HTMLInputElement).form ?? element.closest("form, dialog, [role=dialog]") ?? (element.getRootNode() as ParentNode);
  const namesUser = (field: HTMLInputElement): boolean =>
    /\b(?:username|email)\b/u.test(field.autocomplete) || field.type === "email" || USERNAME.test(field.name + " " + field.id);
  const usernameFor = (scope: ParentNode, password: HTMLInputElement | null): HTMLInputElement | undefined => {
    const filled = inputsIn(scope).filter((field) => field.value !== "" && !isPassword(field));
    const before = filled.filter((field) => password && field.compareDocumentPosition(password) & Node.DOCUMENT_POSITION_FOLLOWING && visible(field));
    return filled.find((field) => /\busername\b/u.test(field.autocomplete)) ?? filled.find((field) => namesUser(field) && visible(field)) ?? before.at(-1);
  };
  /** A form that changes or repeats a password has several. The new one counts. */
  const passwordIn = (scope: ParentNode): HTMLInputElement | undefined => {
    const filled = inputsIn(scope).filter((field) => field.value !== "" && isPassword(field) && visible(field));
    return filled.find((field, index) => filled.slice(index + 1).some((other) => other.value === field.value)) ??
      (filled.length > 1 ? filled.find((field) => /\bnew-password\b/u.test(field.autocomplete)) : undefined) ?? filled[0];
  };
  const errorSigns = (passwordVisible: boolean): string[] => [...roots].flatMap((root) => [
    ...inputsIn(root).filter((field) => field.ariaInvalid === "true" && visible(field)).map((field) => "field " + field.name + " " + field.id),
    ...[...root.querySelectorAll(ALERTS)].slice(0, 50).filter(visible).map((alert) => (alert.textContent ?? "").trim().slice(0, 300))
      .filter((message) => message !== "" && (passwordVisible || WRONG.test(message))),
  ]);

  const stop = (): void => {
    attempt = null;
    observer.disconnect();
    clearTimeout(check);
    clearTimeout(forget);
    check = forget = undefined;
  };
  const send = (username: HTMLInputElement | undefined, password: HTMLInputElement | null): void => {
    if (token === null || [username, password].some((field) => field?.closest(IGNORED))) return stop();
    const encoder = new TextEncoder();
    const secret = { username: encoder.encode(username?.value ?? ""), password: encoder.encode(password?.value ?? "") };
    signsBefore = new Set(errorSigns(true));
    sentAt = performance.now();
    try {
      ipc.send(LOGIN_CAPTURE_CHANNEL, {
        token, origin: location.origin, ...secret, usernameField: username ? hintsOf(username) : null, passwordField: password ? hintsOf(password) : null,
      });
    } finally {
      secret.username.fill(0);
      secret.password.fill(0);
    }
    stop();
  };
  /** The person pressed Enter or a sign-in button, or a form was submitted. */
  const submitted = (scope: ParentNode): void => {
    if (performance.now() - sentAt < ONE_SIGN_IN_MS) return;
    const password = passwordIn(scope);
    if (password) return send(usernameFor(scope, password), password);
    const username = usernameFor(scope, null);
    if (username && namesUser(username) && !inputsIn(scope).some((field) => isPassword(field) && visible(field))) send(username, null);
  };
  /** Pages that sign in without a form: the address changes or the field goes away once a request was answered. */
  const settle = (): void => {
    check = undefined;
    if (!attempt || !(attempt.moved || !visible(attempt.field))) return;
    if (lastResponseAt > attempt.typedAt) return sendAttempt();
    forget ??= setTimeout(stop, FORGET_AFTER_MS);
  };
  const sendAttempt = (): void => {
    if (!attempt || attempt.field.value === "") return stop();
    send(attempt.username, attempt.field);
  };
  const settleSoon = (): void => { if (attempt) check ??= setTimeout(settle, 100); };
  const observer = new MutationObserver(settleSoon);

  const onInput = (event: Event): void => {
    const field = event.composedPath()[0];
    if (!event.isTrusted || token === null || !(field instanceof HTMLInputElement) || !isText(field)) return;
    const root = field.getRootNode();
    if (root instanceof ShadowRoot) roots.add(root);
    if (!isPassword(field)) {
      if (!attempt || scopeOf(field) !== scopeOf(attempt.field)) return;
      attempt.typedAt = performance.now();
      attempt.username = usernameFor(scopeOf(field), attempt.field);
      return;
    }
    stop();
    attempt = { field, username: usernameFor(scopeOf(field), field), typedAt: performance.now(), pressedAt: -Infinity, moved: false };
    for (const watched of roots) {
      observer.observe(watched, { subtree: true, childList: true, attributes: true, attributeFilter: ["class", "style", "hidden", "open", "aria-hidden"] });
    }
  };
  const onKeyDown = (event: KeyboardEvent): void => {
    const field = event.composedPath()[0];
    if (!event.isTrusted || event.repeat || isComposing(event)) return;
    if (event.key === "Escape") return stop();
    if (event.key !== "Enter" || !(field instanceof HTMLInputElement) || !isText(field)) return;
    if (!isPassword(field) && !namesUser(field) && field !== usernameFor(scopeOf(field), attempt?.field ?? null)) return;
    submitted(scopeOf(field));
  };
  const onClick = (event: MouseEvent): void => {
    const control = event.composedPath().find((node): node is HTMLElement => node instanceof HTMLElement && node.matches(CONTROL));
    if (!event.isTrusted || !control) return;
    const label = labelOf(control);
    const signsIn = SIGN_IN.test(label);
    if (LEAVE.test(label) || (control.matches("a[href]") && !signsIn)) return stop();
    const submits = (control instanceof HTMLButtonElement || control instanceof HTMLInputElement) && control.form && /^(?:submit|image)$/u.test(control.type);
    if (submits || signsIn) return submitted(attempt && !submits ? scopeOf(attempt.field) : scopeOf(control));
    if (attempt) attempt.pressedAt = performance.now();
  };
  const install = (): void => {
    installed = true;
    addEventListener("input", onInput, true);
    addEventListener("keydown", onKeyDown, true);
    addEventListener("click", onClick, true);
    addEventListener("submit", (event) => {
      if (event.isTrusted && navigator.userActivation.isActive && event.target instanceof HTMLFormElement) submitted(event.target);
    }, true);
    // Main still knows this document as the sender here. At pagehide it may not.
    addEventListener("beforeunload", () => {
      if (attempt && performance.now() - attempt.pressedAt < PRESS_COUNTS_MS) sendAttempt();
    });
    // pushState, replaceState and a changed hash. Going back or forward is no sign-in.
    (window as unknown as { readonly navigation: EventTarget }).navigation.addEventListener("currententrychange", (event) => {
      if (!attempt || !/^(?:push|replace)$/u.test(String((event as Event & { readonly navigationType?: unknown }).navigationType))) return;
      attempt.moved = true;
      settleSoon();
    });
    new PerformanceObserver((entries) => {
      for (const entry of entries.getEntries() as PerformanceResourceTiming[]) {
        if (/^(?:fetch|xmlhttprequest)$/u.test(entry.initiatorType)) lastResponseAt = Math.max(lastResponseAt, entry.responseEnd);
      }
      settleSoon();
    }).observe({ type: "resource" });
  };

  ipc.on(LOGIN_CONTROL_CHANNEL, (_event, control) => {
    if (control.type === "probe") {
      const fields = [...roots].flatMap(inputsIn).filter(visible).slice(0, 101).map(hintsOf);
      const error = errorSigns(fields.some(({ type }) => type === "password")).some((sign) => !signsBefore.has(sign));
      return ipc.send(LOGIN_STATE_CHANNEL, { request: control.request, error, loading: document.readyState === "loading", fields });
    }
    token = control.type === "arm" ? control.token : null;
    if (token === null) stop();
    else if (!installed) install();
  });
}
