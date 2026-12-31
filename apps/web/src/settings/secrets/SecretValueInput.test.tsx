// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { V1I18n } from "../../i18n.tsx";
import { getSecretsCopy } from "./copy.ts";
import { generateValue } from "./generateValue.ts";
import { ForgetSecretValueOnFailure } from "./forgetOnFailure.ts";
import { SecretCreatePanel } from "./SecretCreatePanel.tsx";

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

let unmount = () => {};
beforeEach(() => {
  vi.useFakeTimers();
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
});
afterEach(() => {
  unmount();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it("makes values of the asked length with each kind of character, and draws a byte again that would favour some", () => {
  for (let round = 0; round < 200; round += 1) {
    expect(generateValue(16, true)).toMatch(/^(?=.*[A-Z])(?=.*[a-z])(?=.*[2-9])(?=.*[!@#$%^&*\-_=+?])[A-HJ-NP-Za-km-z2-9!@#$%^&*\-_=+?]{16}$/);
    expect(generateValue(32, false)).toMatch(/^(?=.*[A-Z])(?=.*[a-z])(?=.*[2-9])[A-HJ-NP-Za-km-z2-9]{32}$/);
  }
  // 228 is the last whole multiple of the 57 letters and digits.
  const bytes = [255, 228, 0, 24, 49];
  vi.spyOn(crypto, "getRandomValues").mockImplementation((target) => { (target as Uint8Array)[0] = bytes.shift()!; return target; });
  expect([generateValue(3, false), bytes]).toEqual(["Aa2", []]);
});

it.each([["typing", false], ["a failed save that clears the form", true]])("saves the generated value, and copies it only until %s", async (_what, clears) => {
  const writeText = vi.fn(async (_: string) => {});
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  const page = document.body.appendChild(document.createElement("div"));
  const root = createRoot(page);
  unmount = () => { act(() => root.unmount()); page.remove(); };
  const onSubmit = vi.fn(async () => ({ ok: false as const, message: "Refused" }));
  await act(async () => root.render(<V1I18n><ForgetSecretValueOnFailure.Provider value={clears}><SecretCreatePanel copy={getSecretsCopy("en")} onSubmit={onSubmit} onCancel={() => {}} /></ForgetSecretValueOnFailure.Provider></V1I18n>));
  await act(() => vi.advanceTimersByTimeAsync(600));
  const button = (label: string) => [...page.querySelectorAll("button")].find((item) => item.textContent === label);
  const press = (label: string) => act(async () => button(label)!.click());
  const input = page.querySelector<HTMLInputElement>('[name="secretValue"]')!;
  const type = (field: HTMLInputElement, value: string) => act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(field, value);
    field.dispatchEvent(new Event("input", { bubbles: true }));
  });
  expect(button("Copy generated value")).toBeUndefined();
  await press("Generate");
  const value = input.value;
  const attributes = [...page.querySelectorAll("*")].flatMap((element) => [...element.attributes].map((attribute) => attribute.value));
  expect([value.length, input.type, [page.textContent, ...attributes].some((shown) => shown?.includes(value))]).toEqual([24, "password", false]);
  await press("Copy generated value");
  writeText.mockRejectedValueOnce(new Error("denied"));
  await press("Copy generated value");
  expect([writeText.mock.calls, page.querySelector('[role="status"]')?.textContent]).toEqual([[[value], [value]], "Couldn't copy the value."]);
  await type(page.querySelector<HTMLInputElement>('[name="secretName"]')!, "shop");
  await press("Save secret");
  expect(onSubmit).toHaveBeenCalledWith(expect.objectContaining({ name: "shop", value }));
  if (!clears) await type(input, "typed");
  expect([input.value, button("Copy generated value"), page.querySelector('[role="alert"]')?.textContent]).toEqual([clears ? "" : "typed", undefined, "Refused"]);
});
