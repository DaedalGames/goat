// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { V1I18n } from "../../i18n.tsx";
import { getSecretsCopy } from "./copy.ts";
import { generateValue } from "./generateValue.ts";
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
    expect(generateValue(16, true)).toMatch(/^(?=.*[A-Z])(?=.*[a-z])(?=.*[2-9])(?=.*[!@#$%^&*\-_=+?])[A-HJ-NP-Za-kmnp-z2-9!@#$%^&*\-_=+?]{16}$/);
    expect(generateValue(32, false)).toMatch(/^(?=.*[A-Z])(?=.*[a-z])(?=.*[2-9])[A-HJ-NP-Za-kmnp-z2-9]{32}$/);
  }
  // 224 is the last whole multiple of the 56 letters and digits.
  const bytes = [255, 224, 0, 24, 48];
  vi.spyOn(crypto, "getRandomValues").mockImplementation((target) => { (target as Uint8Array)[0] = bytes.shift()!; return target; });
  expect([generateValue(3, false), bytes]).toEqual(["Aa2", []]);
});

it("saves the generated value, and copies it only until somebody changes it", async () => {
  const writeText = vi.fn(async (_: string) => {});
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  const page = document.body.appendChild(document.createElement("div"));
  const root = createRoot(page);
  unmount = () => { act(() => root.unmount()); page.remove(); };
  const onSubmit = vi.fn(async () => ({ ok: false as const, message: "Refused" }));
  await act(async () => root.render(<V1I18n><SecretCreatePanel copy={getSecretsCopy("en")} onSubmit={onSubmit} onCancel={() => {}} /></V1I18n>));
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
  expect([value.length, input.type, page.innerHTML.includes(value)]).toEqual([24, "password", false]);
  await press("Copy generated value");
  expect(writeText.mock.calls).toEqual([[value]]);
  await type(page.querySelector<HTMLInputElement>('[name="secretName"]')!, "shop");
  await press("Save secret");
  expect(onSubmit).toHaveBeenCalledWith(expect.objectContaining({ name: "shop", value }));
  await type(input, "typed");
  expect([button("Copy generated value"), button("Copied")]).toEqual([undefined, undefined]);
});
