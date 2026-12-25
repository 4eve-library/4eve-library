# Accessibility

Target: WCAG 2.2 level AA for the reader, search, library and recovery journeys.

## Automated evidence (Microsoft Edge, Playwright, axe-core 4.14.1)

| Check | Where | Result |
| --- | --- | --- |
| axe rules tagged wcag2a, wcag2aa, wcag21a, wcag21aa, wcag22aa on home, search results, edition, restricted edition, reader, library, settings, preserve, about | `apps/web/e2e/a11y.spec.ts`, in English/light, Romanian/dark, English/sepia, Romanian/high contrast | 0 violations |
| Same rules with reader panels (contents, find, notes, settings) and dialogs (cite, report, shelf) open | `a11y.spec.ts` | 0 violations |
| Contrast of every semantic colour pair in five theme blocks (28 pairs: text 4.5:1, controls and focus 3:1) | `apps/web/tests/contrast.test.ts` | pass |
| Keyboard: skip link first, visible 3 px focus outline, `/` to search, arrow keys through results, reader shortcuts | `a11y.spec.ts`, `journeys.spec.ts` | pass |
| No horizontal overflow or clipped controls at 360, 390, 768, 1280, 1920 and 3440 CSS px; pseudo-locale with ~35% longer strings at 360 and 1280 px | `layout.spec.ts` | pass |

The desktop app's launcher (`apps/desktop/ui`) is checked with the same axe rules through its real
window (WebView2 on Windows, WebKitGTK on Linux) in `apps/desktop/tests/desktop.e2e.mjs`: on the
first screen and with the volunteer section showing a kept collection, 0 violations. It has a skip
link, labelled fields with help text tied by `aria-describedby`, status regions that stay in the
accessibility tree, focus returned to the control used after a list is redrawn, a confirmation
inside the page (no modal browser dialogs) before stopping a collection, and a layout that works
at 360 px. Library windows show the web interface covered above.

The mobile app (`apps/mobile`) uses native accessibility roles, names and states (buttons, headings,
selected language), announces status changes in a polite live region, keeps touch targets at least
48 dp, follows the system font size and offers larger reading text; its journeys on an Android
emulator check that every control a person can press has a name a screen reader announces. TalkBack
itself was not used.

## Design decisions

* Semantic HTML landmarks, one `h1` per page, labelled regions and dialogs (`<dialog>` with
  focus return), `aria-live` status messages for search counts, saves and errors.
* `<html lang>` matches the interface language before any script runs; book titles and text
  carry their own `lang`.
* Unavailable actions remain visible with `aria-disabled` and a text reason linked by
  `aria-describedby`; status never relies on colour alone (symbols and text accompany it).
* Scans are images with descriptive alternative text and are never presented as text; OCR
  is labelled as automatic and possibly wrong; untagged PDFs are flagged.
* Reflowable text honours user size, spacing, line length and font; zoom is never disabled.
* Reduced motion follows the operating system and can be forced in *Settings*.
* Touch targets are at least 36 px high (44 px for primary controls).

## Not yet verified

* Manual testing with screen readers (NVDA, JAWS, VoiceOver, TalkBack) has not been done in
  this environment; automated checks cannot establish full conformance.
* Print output was not checked on paper.
* Right-to-left layout uses logical CSS properties, but no right-to-left locale exists yet.
