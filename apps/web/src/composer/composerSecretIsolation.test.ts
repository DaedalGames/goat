import { expect, it } from "vitest";
import { findComposerSecrets, formatMaskedSecretPreview, replaceComposerSecrets } from "./composerSecretIsolation.ts";

const OPENAI = "sk-proj-1234567890abcdef9876";
const GITHUB = "ghp_1234567890abcdefghij432100";
const GOOGLE = "AIzaSyD1234567890abcdef1234567890abcd77";
const AWS = "AKIAIOSFODNN7EXAMPLE";

it("finds known keys in env lines, JSON, headers and links, and leaves the text around them", () => {
  const text = ["OPENAI_API_KEY=" + OPENAI, '{"token":"' + GITHUB + '"}', 'curl -H "Authorization: Bearer ' + OPENAI + '" https://example.com?key=' + GOOGLE, "AWS=" + AWS].join("\n");
  const matches = findComposerSecrets(text);
  expect(matches.map((match) => match.rawValue)).toEqual([OPENAI, GITHUB, OPENAI, GOOGLE, AWS]);
  expect(matches[2]?.suggestedName).toBe(matches[0]?.suggestedName);
  expect(replaceComposerSecrets(text, matches, () => "#")).toBe('OPENAI_API_KEY=#\n{"token":"#"}\ncurl -H "Authorization: Bearer #" https://example.com?key=#\nAWS=#');
});

it("takes no guess at a value that has no known key shape", () => {
  for (const text of ["d=[1, 2, 3]", "DB_PASSWORD=hunter2-hunter2-hunter2", "const token = getToken()", "class sk-button-primary-large-rounded"]) {
    expect(findComposerSecrets(text), text).toEqual([]);
  }
});

it("shows no inner part of a key and nothing of a private key", () => {
  expect(formatMaskedSecretPreview(OPENAI, "openai-style-key")).toBe("sk-••••9876");
  expect(formatMaskedSecretPreview("-----BEGIN PRIVATE KEY-----\nMIIE\n-----END PRIVATE KEY-----", "pem-private-key-block")).toBe("PEM •••• KEY");
  expect(formatMaskedSecretPreview("short", "bearer-auth")).toBe("••••••••");
});
