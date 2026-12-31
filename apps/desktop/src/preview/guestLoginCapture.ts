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


/** Fields that were masked once. A page that shows the password makes them text fields. */
const masked = new WeakSet<Element>();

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
const errorSigns = (roots: Iterable<ParentNode>, passwordVisible: boolean): string[] => [...roots].flatMap((root) => [
  ...inputsIn(root).filter((field) => field.ariaInvalid === "true" && visible(field)).map((field) => "field " + field.name + " " + field.id),
  ...[...root.querySelectorAll(ALERTS)].slice(0, 50).filter(visible).map((alert) => (alert.textContent ?? "").trim().slice(0, 300))
    .filter((message) => message !== "" && (passwordVisible || WRONG.test(message))),
]);

interface CapturePorts {
  readonly ipc: {
    send(channel: string, message: LoginCapture | LoginPageState): void;
    on(channel: string, listener: (event: unknown, control: LoginControl) => void): unknown;
  };
  readonly isComposing: (event: KeyboardEvent) => boolean;
}

/** One sign-in at a time. It keeps the fields and never a value: they are read only at the moment of a capture. */
class SignInWatch {
  readonly #ports: CapturePorts;
  readonly #observer = new MutationObserver(() => this.#settleSoon());
  readonly #roots = new Set<Document | ShadowRoot>([document]);
  /** The password a person typed and that was not sent yet. */
  #attempt: { readonly field: HTMLInputElement; username: HTMLInputElement | undefined; typedAt: number; pressedAt: number; moved: boolean } | null = null;
  #token: string | null = null;
  #lastResponseAt = -1;
  #sentAt = -Infinity;
  #check: ReturnType<typeof setTimeout> | undefined;
  #forget: ReturnType<typeof setTimeout> | undefined;
  #signsBefore: ReadonlySet<string> = new Set();

  constructor(ports: CapturePorts) {
    this.#ports = ports;
  }

  arm(token: string | null): void {
    this.#token = token;
    if (token === null) this.#stop();
  }

  stateFor(request: number): LoginPageState {
    const fields = [...this.#roots].flatMap(inputsIn).filter(visible).slice(0, 101).map(hintsOf);
    const signs = errorSigns(this.#roots, fields.some(({ type }) => type === "password"));
    return { request, error: signs.some((sign) => !this.#signsBefore.has(sign)), loading: document.readyState === "loading", fields };
  }

  readonly onInput = (event: Event): void => {
    const field = event.composedPath()[0];
    if (!event.isTrusted || this.#token === null || !(field instanceof HTMLInputElement) || !isText(field)) return;
    const root = field.getRootNode();
    if (root instanceof ShadowRoot) this.#roots.add(root);
    const attempt = this.#attempt;
    if (isPassword(field)) return this.#begin(field);
    if (!attempt || scopeOf(field) !== scopeOf(attempt.field)) return;
    attempt.typedAt = performance.now();
    attempt.username = usernameFor(scopeOf(field), attempt.field);
  };

  readonly onKeyDown = (event: KeyboardEvent): void => {
    const field = event.composedPath()[0];
    if (!event.isTrusted || event.repeat || this.#ports.isComposing(event)) return;
    if (event.key === "Escape") return this.#stop();
    if (event.key !== "Enter" || !(field instanceof HTMLInputElement) || !isText(field)) return;
    if (!isPassword(field) && !namesUser(field) && field !== usernameFor(scopeOf(field), this.#attempt?.field ?? null)) return;
    this.#submitted(scopeOf(field));
  };

  readonly onClick = (event: MouseEvent): void => {
    const control = event.composedPath().find((node): node is HTMLElement => node instanceof HTMLElement && node.matches(CONTROL));
    if (!event.isTrusted || !control) return;
    const label = labelOf(control);
    const signsIn = SIGN_IN.test(label);
    if (LEAVE.test(label) || (control.matches("a[href]") && !signsIn)) return this.#stop();
    const submits = (control instanceof HTMLButtonElement || control instanceof HTMLInputElement) && control.form && /^(?:submit|image)$/u.test(control.type);
    if (submits || signsIn) return this.#submitted(this.#attempt && !submits ? scopeOf(this.#attempt.field) : scopeOf(control));
    if (this.#attempt) this.#attempt.pressedAt = performance.now();
  };

  readonly onSubmit = (event: Event): void => {
    if (event.isTrusted && navigator.userActivation.isActive && event.target instanceof HTMLFormElement) this.#submitted(event.target);
  };

  readonly onLeave = (): void => {
    if (this.#attempt && performance.now() - this.#attempt.pressedAt < PRESS_COUNTS_MS) this.#sendAttempt();
  };

  /** pushState, replaceState and a changed hash. Going back or forward is no sign-in. */
  readonly onAddress = (event: Event & { readonly navigationType?: unknown }): void => {
    if (!this.#attempt || !/^(?:push|replace)$/u.test(String(event.navigationType))) return;
    this.#attempt.moved = true;
    this.#settleSoon();
  };

  onResponses(entries: readonly PerformanceResourceTiming[]): void {
    const answered = entries.filter(({ initiatorType }) => /^(?:fetch|xmlhttprequest)$/u.test(initiatorType));
    this.#lastResponseAt = Math.max(this.#lastResponseAt, ...answered.map(({ responseEnd }) => responseEnd));
    this.#settleSoon();
  }

  #begin(field: HTMLInputElement): void {
    this.#stop();
    this.#attempt = { field, username: usernameFor(scopeOf(field), field), typedAt: performance.now(), pressedAt: -Infinity, moved: false };
    for (const root of this.#roots) {
      this.#observer.observe(root, { subtree: true, childList: true, attributes: true, attributeFilter: ["class", "style", "hidden", "open", "aria-hidden"] });
    }
  }

  #stop(): void {
    this.#attempt = null;
    this.#observer.disconnect();
    clearTimeout(this.#check);
    clearTimeout(this.#forget);
    this.#check = this.#forget = undefined;
  }

  #send(username: HTMLInputElement | undefined, password: HTMLInputElement | null): void {
    if (this.#token === null || [username, password].some((field) => field?.closest(IGNORED))) return this.#stop();
    const encoder = new TextEncoder();
    const secret = { username: encoder.encode(username?.value ?? ""), password: encoder.encode(password?.value ?? "") };
    this.#signsBefore = new Set(errorSigns(this.#roots, true));
    this.#sentAt = performance.now();
    try {
      this.#ports.ipc.send(LOGIN_CAPTURE_CHANNEL, {
        token: this.#token, origin: location.origin, ...secret,
        usernameField: username ? hintsOf(username) : null, passwordField: password ? hintsOf(password) : null,
      });
    } finally {
      secret.username.fill(0);
      secret.password.fill(0);
    }
    this.#stop();
  }

  /** The person pressed Enter or a sign-in button, or a form was submitted. */
  #submitted(scope: ParentNode): void {
    if (performance.now() - this.#sentAt < ONE_SIGN_IN_MS) return;
    const password = passwordIn(scope);
    if (password) return this.#send(usernameFor(scope, password), password);
    const username = usernameFor(scope, null);
    if (username && namesUser(username) && !inputsIn(scope).some((field) => isPassword(field) && visible(field))) this.#send(username, null);
  }

  #sendAttempt(): void {
    if (!this.#attempt || this.#attempt.field.value === "") return this.#stop();
    this.#send(this.#attempt.username, this.#attempt.field);
  }

  #settleSoon(): void {
    if (this.#attempt) this.#check ??= setTimeout(() => this.#settle(), 100);
  }

  /** Pages that sign in without a form: the address changes or the field goes away once a request was answered. */
  #settle(): void {
    this.#check = undefined;
    const attempt = this.#attempt;
    if (!attempt || !(attempt.moved || !visible(attempt.field))) return;
    if (this.#lastResponseAt > attempt.typedAt) return this.#sendAttempt();
    this.#forget ??= setTimeout(() => this.#stop(), FORGET_AFTER_MS);
  }
}

/** Listens to nothing in the page until main arms it. */
export function installLoginCapture(ports: CapturePorts): void {
  let watch: SignInWatch | undefined;
  const listen = (): SignInWatch => {
    const next = new SignInWatch(ports);
    addEventListener("input", next.onInput, true);
    addEventListener("keydown", next.onKeyDown, true);
    addEventListener("click", next.onClick, true);
    addEventListener("submit", next.onSubmit, true);
    // Main still knows this document as the sender here. At pagehide it may not.
    addEventListener("beforeunload", next.onLeave);
    (window as unknown as { readonly navigation: EventTarget }).navigation.addEventListener("currententrychange", next.onAddress);
    new PerformanceObserver((entries) => next.onResponses(entries.getEntries() as PerformanceResourceTiming[])).observe({ type: "resource" });
    return next;
  };
  ports.ipc.on(LOGIN_CONTROL_CHANNEL, (_event, control) => {
    if (control.type === "probe") return ports.ipc.send(LOGIN_STATE_CHANNEL, (watch ?? new SignInWatch(ports)).stateFor(control.request));
    if (control.type === "arm") watch ??= listen();
    watch?.arm(control.type === "arm" ? control.token : null);
  });
}
