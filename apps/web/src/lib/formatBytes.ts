import { uiTextLocale } from "./uiText.ts";

export interface FormatBytesOptions {
  /** Maximum fractional digits for scaled units (`2` gives 3 significant digits; `1` gives compact labels). */
  readonly maxDecimals?: 1 | 2;
}

function formatScaled(value: number, maxDecimals: 1 | 2): string {
  if (maxDecimals === 2) {
    const twoDecimals = value.toFixed(2);
    if (Number(twoDecimals) < 10) return twoDecimals;
    const oneDecimal = value.toFixed(1);
    if (Number(oneDecimal) < 100) return oneDecimal;
    return value.toFixed(0);
  }
  const oneDecimal = value.toFixed(1);
  return Number(oneDecimal) < 10 ? oneDecimal : value.toFixed(0);
}

/** "18.6" with the decimal sign of the interface language ("18,6" in German). */
function localDecimal(text: string): string {
  const digits = text.split(".")[1]?.length ?? 0;
  if (digits === 0) return text;
  return new Intl.NumberFormat(uiTextLocale(), { minimumFractionDigits: digits, maximumFractionDigits: digits, useGrouping: false }).format(Number(text));
}

export function formatBytes(value: number, options?: FormatBytesOptions): string {
  if (!Number.isFinite(value) || value < 0) return "";
  if (Math.round(value) < 1_024) return `${Math.round(value)} B`;
  const maxDecimals = options?.maxDecimals ?? 2;
  const units = ["KB", "MB", "GB", "TB"] as const;
  let next = value / 1_024;
  let unitIndex = 0;
  // Pick the unit after rounding, so 1023.6 KB reads "1.00 MB", not "1024 KB".
  while (Number(formatScaled(next, maxDecimals)) >= 1_024 && unitIndex < units.length - 1) {
    next /= 1_024;
    unitIndex += 1;
  }
  return `${localDecimal(formatScaled(next, maxDecimals))} ${units[unitIndex]}`;
}
