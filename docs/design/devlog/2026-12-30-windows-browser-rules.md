# Browser rules on Windows

`screen.app()` refuses input to web pages and to the address bar of a browser and points to `screen.tab()`. On Windows it
did not know any browser: the driver names an app by the path of its exe, and the list held macOS bundle ids.

The names alone would have blocked too much. The guard proves that an element is not part of a page from the depth of each
row, and the Windows driver leaves unnamed containers out of its tree. So every element would have counted as unproven,
the browser's own dialogs included.

What the pinned 0.87 driver sends, read from Edge, Chrome and Firefox with a local page:

| Part | Row | Rule |
| --- | --- | --- |
| Element in a page | `in_web_content: true` | refused as web content |
| Page | role `Document` | refused as web content |
| Address bar | `Edit`, in Firefox `ComboBox` with id `urlbar-input` | refused as address bar |
| Prompt of a page in Edge and Chrome | inside a nested `Window` | allowed |
| Prompt of a page in Firefox, file dialog | no mark | allowed when the read is complete |
| Buttons and tabs of the browser | no mark | allowed when the read is complete |

A read counts as incomplete when it is filtered or when the driver calls it degraded, which it does for a covered Edge or
Chrome window. An element without a name is never proven. Both are refused as before on macOS.

The programs are arc, brave, chrome, chromium, firefox and msedge, compared by the whole name of the exe. An app that shows
pages through WebView2 runs under its own exe and is not affected. Web apps installed from Edge or Chrome run in the
browser's exe, so the rules cover them, as on macOS.

The address bar is found by its label in English and Korean, as before, and in Firefox by its id. In other languages an
agent can still type into the address bar of Edge and Chrome. Page content does not depend on the language.

NOT RUN: Brave and Arc, which are not installed here, and input on an unlocked desktop.
