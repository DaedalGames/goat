// What the browser itself says about a page, told in GOAT's own words.
//
// Its messages can hold a cookie, a typed address, inline code or a nonce, so no part of their text leaves the browser.
// Three kinds are recognised, and only a directive's name and the hosts of the addresses in them are passed on.

import { isRecord } from "./protocol.ts";
import { classifySensitivePageUrl } from "./sensitiveSurface.ts";

/** A page can make a message as long as it likes. */
const MAX_READ_UNITS = 8_192;
const CORS = /^Access to [\w ]+ at '([^']*)' (?:\(redirected from '[^']*'\) )?from origin '([^']*)' has been blocked by CORS policy: /u;
const MIXED = /^Mixed Content: The page at '([^']*)' was loaded over HTTPS, but requested an insecure [\w ]+ '([^']*)'/u;
const POLICY = /violates the following (report-only )?Content Security Policy directive: "([a-z-]+)[ ";]/u;
const DIRECTIVE = /^(?:(?:default|script|style|img|font|connect|media|object|frame|child|worker|manifest)-src(?:-elem|-attr)?|frame-ancestors|form-action|base-uri|trusted-types|require-trusted-types-for)$/u;

function originOf(address: unknown): string | undefined {
  if (typeof address !== "string" || !URL.canParse(address)) return undefined;
  const { origin } = new URL(address);
  return origin === "null" ? undefined : origin;
}

/** The host alone: the masking of log lines replaces whole addresses. */
const hostOf = (address: unknown): string | undefined => originOf(address)?.replace(/^\w+:\/\//u, "");

function told(text: string, url: unknown): { readonly text: string; readonly page: string | undefined } | undefined {
  const [, asked, from] = CORS.exec(text) ?? [];
  if (from !== undefined) {
    const reason = text.includes("No 'Access-Control-Allow-Origin' header is present") ? " The answer has no Access-Control-Allow-Origin header." : "";
    return { text: "CORS blocked a request to " + (hostOf(asked) ?? "another address") + "." + reason, page: originOf(from) };
  }
  const [, page, insecure] = MIXED.exec(text) ?? [];
  if (page !== undefined) return { text: "Mixed content: the page asked for something insecure from " + (hostOf(insecure) ?? "another address") + ".", page: originOf(page) };
  const [, isReport, directive = ""] = POLICY.exec(text) ?? [];
  if (!DIRECTIVE.test(directive)) return undefined;
  const blocked = hostOf(/'(https?:\/\/[^']*)'/u.exec(text)?.[1]) ?? "something in the page";
  return { text: "Content Security Policy " + directive + (isReport ? " would block " : " blocked ") + blocked + ".", page: originOf(url) };
}

/** The entry for the host, or undefined for a message that stays here. Chrome repeats old ones, so their time counts. */
export function browserMessage({ entry }: Record<string, unknown>, since: number): Record<string, unknown> | undefined {
  if (!isRecord(entry)) return undefined;
  const { level, text, timestamp, url } = entry;
  if (typeof text !== "string" || typeof timestamp !== "number" || !(timestamp >= since)) return undefined;
  if (typeof url === "string" && classifySensitivePageUrl(url) !== null) return undefined;
  const message = told(text.slice(0, MAX_READ_UNITS), url);
  return message && { entry: { level, timestamp, text: message.text, url: message.page } };
}
