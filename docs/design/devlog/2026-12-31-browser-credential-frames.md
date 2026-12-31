# Credential fills in frames, and secrets left in memory

Base: c848569e7cc9d16137daf725c993d64546892985.

## Problem

- A page made to deceive can put a real sign-in frame of another site inside itself. The fill checked only the frame's own
  origin, so a saved login could be typed there.
- crates/goat2-host-screen/src/direct_cdp/ops_fill.rs read the browser's "Cannot find context" as proof that nothing was
  typed. A page that takes its frame away on the input gives the same answer after the secret arrived. The fence was lifted
  and the one-use ref went back.
- Copies of filled and observed secrets were freed without being cleared.

## Decisions

- A frame takes a login, secret or one-time code only when it and every document around it are https and share one
  registrable domain. Names under a private suffix, such as two customers of github.io, are different sites. A chain of
  documents that all have the secret's own origin stays allowed as before, also over http.
- The browser lists the origins around the frame (ancestorOrigins) in an isolated world. The host judges the list before
  any secret is sent, and the call that types compares it again. Anything else answers top_origin_mismatch, and the ref
  stays usable.
- This ends fills into embedded sign-ins of another site. The person completes those, or the agent opens the sign-in
  site in the tab itself.
- A lost context after the call started counts as an unknown outcome. The tab stays fenced until it closes.
- The fill arguments, the fill memory, the secrets seen on a tab and the redactor's forms are cleared when dropped.

## Limits

- Copies inside the CDP message, the WebSocket buffer and the relay request are not cleared. Neither are short-lived
  copies of the redactor's forms while it is built.
- direct_cdp/witness.rs keeps only hashes, counters and flags, so nothing there needed clearing.

## Checks

The pull request lists the commands and results.
