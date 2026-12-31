# CAPTCHAs in ordinary pages go to the person

GOAT knew a CAPTCHA only by the address of the page. One inside an ordinary page looked like any other button, so an agent
could click it.

## Rule

GOAT detects a challenge and hands it to the person. It never clicks, answers, avoids or waits out one.

## Decisions

- One page script (page-scripts/challenge_probe.js) looks for reCAPTCHA, hCaptcha, Cloudflare Turnstile and its full page,
  DataDome, PerimeterX and Arkose. Both engines run the same file in their isolated world.
- A challenge counts when a person can see it (30 by 30 pixels or more) and it is not answered yet. An invisible widget does
  not count, its open puzzle does. The script reads whether a token is there and never the token.
- Where several widgets share a container, all of them need an answer. The whole page is looked at, whatever its size.
- The engine looks right before each call that could act on the page. Nothing is remembered between calls, so the agent can go
  on as soon as the person has answered.
- While a challenge shows, click, typing, keys, paste, set value, select, drag, upload, evaluate, wait for function, route and
  clear storage are refused as auth_wall with nothing sent. This holds for the whole page, also when the widget belongs to one
  form. Reading, leaving the page and saved logins and secrets stay possible.
- A page that cannot be looked at gets no such call either: an open dialog, open developer tools, a lost tab, or no answer in
  time (three seconds on Desktop). The dialog call itself still works, because it is how the page gets readable again.
- A checked click that did not take is tried once more. The engine looks again before that second click.
- Hover, scroll, text selection and emulation stay possible, as on a page whose address is a challenge. None of them presses.
- An observation names the challenge as authWall, kind bot_challenge, like a page whose address is a challenge.
- The script is on the list of reads that the host declares to the Chrome extension, so an attached tab does not take it for
  an action.

## Limits

- A widget inside a closed shadow root or inside a frame of another site is not found, unless its container names it.
- A challenge that appears between the look and the action, or between the steps of one action, is not seen by that action.
- The note of a challenge is left out of an observation that would otherwise be too large. The refusal does not depend on it.
- A page can forge the signs of an answered widget. That stops the refusal for its own challenge.
- Nothing opens a handoff for the person yet, and nothing checks that the person is done. That is the next pull request.

## Checks

- a_challenge_is_named_and_nothing_that_could_act_on_the_page_is_sent runs the direct engine in real Chrome. It fails when the
  check before an action is taken out.
- ScreenTabChromium.test.ts shows the Desktop engine 18 pages in real Chrome, with the vendors' addresses blocked.
- The first review found an unreadable page taken for one without a challenge, a second click after the first brought up a
  challenge, a widget hidden by its neighbour's answer, and paste missing on Desktop. Each is fixed. Each fix except paste
  was taken out in turn, and a test failed every time. The paste test failed before its fix.
- Desktop: Chrome can give an element's old place right after the page moved, so a click there is refused as occluded with
  nothing sent. This is older than this change. The test uses the click's own timeoutMs.
- NOT RUN: a real vendor's challenge, the packaged Desktop app and an attached Chrome tab.
- NOT RUN: the whole workspace Rust build and tests, because the machine lacks the OpenSSL headers.
