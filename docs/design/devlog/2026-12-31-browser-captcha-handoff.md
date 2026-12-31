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
- The engine looks right before each call that could act on the page. Nothing is remembered between calls, so the agent can go
  on as soon as the person has answered.
- While a challenge shows, click, typing, keys, paste, set value, select, drag, upload, evaluate, wait for function, route and
  clear storage are refused as auth_wall with nothing sent. This holds for the whole page, also when the widget belongs to one
  form. Reading, leaving the page and saved logins and secrets stay possible.
- An observation names the challenge as authWall, kind bot_challenge, like a page whose address is a challenge.
- The script is on the list of reads that the host declares to the Chrome extension, so an attached tab does not take it for
  an action.

## Limits

- A widget inside a closed shadow root or inside a frame of another site is not found, unless its container names it.
- A page that cannot be read counts as one without a challenge. That covers an open dialog and, on Desktop, a page that does
  not answer within a second.
- A challenge that appears between the look and the action is not seen by that action.
- Nothing opens a handoff for the person yet, and nothing checks that the person is done. That is the next pull request.

## Checks

- a_challenge_is_named_and_nothing_that_could_act_on_the_page_is_sent runs the direct engine in real Chrome. It fails when the
  check before an action is taken out.
- ScreenTabChromium.test.ts shows the Desktop engine 17 pages in real Chrome, with the vendors' addresses blocked.
- Desktop: Chrome can give an element's old place right after the page moved, so a click there is refused as occluded with
  nothing sent. This is older than this change. The test uses the click's own timeoutMs.
- NOT RUN: a real vendor's challenge, the packaged Desktop app and an attached Chrome tab.
- NOT RUN: the whole workspace Rust build and tests, because the machine lacks the OpenSSL headers.
