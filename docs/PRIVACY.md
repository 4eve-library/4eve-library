# Privacy

4Eve Library is designed to know as little as possible about readers. This page describes
what the software does today; it is not a legal privacy notice for any particular operator.

## What the web app and the node do not do

* No accounts, no tracking, no analytics, no advertising code, no remote fonts and no
  third-party requests. The browser talks only to the node that served the app.
* Search words are never placed in URLs by default and are sent to the node in a POST
  body. The node does not log queries, edition or file identifiers, or client addresses: its
  request log (`FOUR_EVE_LOG=info`) records only the method, the route template and the
  status.
* Questions to the research assistant and the connections explored in the knowledge graph are
  not logged or stored by the node either (`docs/INTELLIGENCE.md`).
* `Referrer-Policy: no-referrer` is sent with every response and set in every page.
* The audit log (`4eve events`) records curatorial actions, never searches or reading.

## What stays in your browser

| Data | Where | Leaves the device? |
| --- | --- | --- |
| Language, theme, motion and reader settings, selected collection | localStorage | no |
| Current search and the last search of this tab | sessionStorage (cleared when the tab closes) | no, except the search request itself |
| Shelves, favorites, reading progress, notes, highlights, bookmarks, saved searches | IndexedDB | only if you export them |
| Offline copies of editions | IndexedDB, after checksum verification | no |
| Application shell for offline start | Cache Storage | no (contains no personal data) |

The browser test `apps/web/e2e/library.spec.ts` checks that no request carries personal
data such as a shelf name.

## Export, import and deletion

*My Library* exports all personal data as `4eve.personal-export/1` JSON (offline copies are
listed but not included) and notes as Markdown; it imports a previous export after
validating every record; *Delete all my data* removes the IndexedDB database and every
`4eve.*` preference. Copies you exported, printed or downloaded are outside the app's
control and are not deleted.

## The desktop app

The desktop app (`apps/desktop`) keeps three small files in its configuration folder on this
computer: the libraries opened recently (folder, title, the reference chosen and the port its node
used), the interface language, and, for people who help preserve collections, the folder for the
copies, the limits and the result of the last automatic update. It sends nothing anywhere. Library
windows keep books saved for offline reading and notes in the web view's storage for that library,
like a browser does; *My Library* exports and deletes them as described above. Removing a library
from the recent list never touches its folder. Volunteer copies contact only the sources a person
added, only to fetch the collections they chose; the app serves nothing to other computers.

## The mobile app

The mobile app (`apps/mobile`) keeps the library address, the interface language and the editions
you save in its own storage on the device. It has no account and sends no analytics; it asks only for
Internet access, and its data is excluded from the device's backups. It contacts only the library
address you entered. Saved editions are removed from the device when you remove them, and editions the
library has withdrawn are removed when the app checks with the library.

## Operators

An operator controls the node and could change its logging. Readers who need stronger
guarantees can run their own node or read exported bundles offline with the recovery tools.
Peer hosting is not implemented; when it is, its privacy trade-offs (network identifiers and
interest disclosure) will be explained before anyone opts in.

## Reports and rights cases

* Reports are files the reader saves and sends; the node has no report intake. The reader's
  device keeps the report's tracking token, the edition and the description, never the
  contact details or evidence (those travel only in the file the reader sends).
* The library keeps a SHA-256 hash of the token. `POST /api/v1/case-status` answers with the
  case state, outcomes and public reasons only. Tokens are sent in request bodies, never in
  URLs, and the node does not log them.
* Case files (summary, reporter contact, evidence, grounds, private notes) stay in the
  operator's workspace, are never exported, and are erased with `4eve case redact` after
  closure. Audit events contain identifiers and outcomes only.
