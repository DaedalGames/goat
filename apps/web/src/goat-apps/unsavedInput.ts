/** "maybe": the person only pressed something. GOAT cannot see whether that changed anything in the app. */
export type Unsaved = "no" | "maybe" | "yes";

/** What an agent's call stores right after it says nothing about the words of the person. */
const AFTER_CALL_MS = 5_000;

/** An app stores a change a moment after it. GOAT Canvas takes 0.9 s on screen and up to 2.1 s out of sight, where timers are slower. */
const STORES_WITHIN_MS = 2_500;
/** One change can take several writes, each after the one before. */
const NEXT_WRITE_MS = 500;

/**
 * Whether a page may hold something that the person did in it and that is not stored. Everything done counts as stored once
 * a write succeeds that began later, unless the write is an agent's. A key whose last write failed is not stored.
 */
export class UnsavedInput {
  private presses = 0;
  private changedAt = 0;
  private saved = 0;
  private calls = 0;
  private lastCall = -Infinity;
  /** Keys whose last write was refused, and whether it was an agent's. */
  private readonly failed = new Map<string, boolean>();
  private reported: Unsaved = "no";
  private writes = 0;
  private storedBy = 0;
  private readonly report: (unsaved: Unsaved) => void;
  private readonly settles: (at: number, isRefused: boolean) => void;

  /**
   * `settles`: until when something done in the page, by a person or an agent, may still have to be stored. Infinity: a call or a
   * write is under way. `isRefused`: the last write of a key was refused, so waiting does not help.
   */
  constructor(report: (unsaved: Unsaved) => void, settles: (at: number, isRefused: boolean) => void = () => {}) {
    this.report = report;
    this.settles = settles;
  }

  private waits(ms: number): void {
    this.storedBy = Math.max(this.storedBy, Date.now() + ms);
    this.settles(this.calls > 0 || this.writes > 0 ? Infinity : this.storedBy, this.failed.size > 0);
  }

  /** `changed`: typed, pasted, dropped or dragged, and not only pressed. */
  input(changed: boolean): void {
    this.presses += 1;
    if (changed) {
      this.changedAt = this.presses;
      this.waits(STORES_WITHIN_MS);
    }
    this.tell(true);
  }

  callStarts(): void {
    this.calls += 1;
    this.waits(0);
  }

  callEnds(): void {
    this.calls -= 1;
    this.lastCall = Date.now();
    this.waits(STORES_WITHIN_MS);
  }

  write(key: string, answer: Promise<{ readonly ok: boolean; readonly code?: string | undefined; readonly conflictKey?: string | undefined }>): void {
    const isOfAgent = this.calls > 0 || Date.now() - this.lastCall < AFTER_CALL_MS;
    const upTo = isOfAgent ? 0 : this.presses;
    this.writes += 1;
    this.waits(0);
    void answer.then(({ ok, code, conflictKey }) => {
      this.writes -= 1;
      // A value that lost against a newer one is stored too, as a copy.
      if (ok || conflictKey) {
        this.saved = Math.max(this.saved, upTo);
        this.failed.delete(key);
      } else if (code !== "conflict") this.failed.set(key, isOfAgent);
      // The app got what is stored now, and writes again if its own change is missing there.
      this.waits(code === "conflict" ? STORES_WITHIN_MS : NEXT_WRITE_MS);
      this.tell();
    });
  }

  private tell(isInput = false): void {
    const unsaved = [...this.failed.values()].includes(false) || this.changedAt > this.saved ? "yes" : this.presses > this.saved ? "maybe" : "no";
    if (isInput || unsaved !== this.reported) this.report(unsaved);
    this.reported = unsaved;
  }
}
