import { afterEach, expect, it } from "vitest";
import { loadWebLocale, setWebLocaleForTest } from "../i18n/index.ts";
import { formatBytes } from "./formatBytes.ts";

afterEach(() => setWebLocaleForTest(null));

it("writes a size with the decimal sign of the interface language", async () => {
  const size = 18.6 * 1024 ** 3;
  expect(formatBytes(size)).toBe("18.6 GB");
  for (const [locale, text] of [["de", "18,6 GB"], ["es", "18,6 GB"], ["fr", "18,6 GB"], ["pt-BR", "18,6 GB"], ["ru", "18,6 GB"], ["ja", "18.6 GB"], ["ko", "18.6 GB"], ["zh", "18.6 GB"]] as const) {
    await loadWebLocale(locale);
    setWebLocaleForTest(locale);
    expect(formatBytes(size), locale).toBe(text);
    expect(formatBytes(512), locale).toBe("512 B");
  }
});

it("returns an empty string for negative or non-finite values", () => {
  expect(formatBytes(-1)).toBe("");
  expect(formatBytes(Number.NaN)).toBe("");
  expect(formatBytes(Number.POSITIVE_INFINITY)).toBe("");
});

it("supports compact formatting with at most one decimal digit", () => {
  expect([
    formatBytes(512, { maxDecimals: 1 }),
    formatBytes(2048, { maxDecimals: 1 }),
    formatBytes(50 * 1024, { maxDecimals: 1 }),
    formatBytes(3 * 1024 * 1024, { maxDecimals: 1 }),
  ]).toEqual(["512 B", "2.0 KB", "50 KB", "3.0 MB"]);
});
