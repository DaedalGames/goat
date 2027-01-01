import { afterEach, expect, it, vi } from "vitest";
import { UnsavedInput, type Unsaved } from "./unsavedInput.ts";

afterEach(() => { vi.useRealTimers(); });

it("takes what the person typed for stored only after a write of their own", async () => {
  vi.useFakeTimers();
  let now: Unsaved = "no";
  const input = new UnsavedInput((unsaved) => { now = unsaved; });
  const write = async (ok: boolean) => { input.write("doc", Promise.resolve({ ok })); await vi.advanceTimersByTimeAsync(1); return now; };
  input.input(false);
  expect(now).toBe("maybe");
  input.input(true);
  input.callStarts();
  expect(await write(true), "a write for the agent's call").toBe("yes");
  input.callEnds();
  expect(await write(true), "right after the call").toBe("yes");
  await vi.advanceTimersByTimeAsync(5_000);
  expect(await write(false)).toBe("yes");
  expect(await write(true)).toBe("no");
});

it("says until when the last change may still have to be stored", async () => {
  vi.useFakeTimers();
  let at = 0, refused = false, unsaved: Unsaved = "no";
  const left = () => at - Date.now();
  const input = new UnsavedInput((is) => { unsaved = is; }, (until, isRefused) => { at = until; refused = isRefused; });
  input.input(false);
  expect(at, "a press alone changes nothing").toBe(0);
  input.callStarts();
  expect(left()).toBe(Infinity);
  input.callEnds();
  expect(left()).toBe(2_500);
  await vi.advanceTimersByTimeAsync(2_400);
  input.write("other", Promise.resolve({ ok: false }));
  await vi.advanceTimersByTimeAsync(0);
  expect([refused, unsaved], "a change of the agent, and no words of the person").toEqual([true, "maybe"]);
  input.write("other", Promise.resolve({ ok: true }));
  await vi.advanceTimersByTimeAsync(0);
  const write = Promise.withResolvers<{ ok: boolean }>();
  input.write("doc", write.promise);
  expect(left()).toBe(Infinity);
  write.resolve({ ok: true });
  await vi.advanceTimersByTimeAsync(0);
  expect(left(), "another write may follow").toBe(500);
  input.input(true);
  expect(left()).toBe(2_500);
  input.write("doc", Promise.resolve({ ok: false }));
  await vi.advanceTimersByTimeAsync(0);
  expect([left(), refused], "a longer wait does not store it").toEqual([2_500, true]);
  input.write("doc", Promise.resolve({ ok: false, code: "conflict", conflictKey: "conflict/doc/1" }));
  await vi.advanceTimersByTimeAsync(0);
  expect([left(), refused]).toEqual([2_500, false]);
  // Lost against another page: the app merges, and has nothing to write when its change is there already.
  await vi.advanceTimersByTimeAsync(1_000);
  input.write("doc", Promise.resolve({ ok: false, code: "conflict" }));
  await vi.advanceTimersByTimeAsync(0);
  expect([left(), refused]).toEqual([2_500, false]);
});
