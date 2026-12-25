# Reading with 4Eve Library

No account, subscription or online identity is needed. Everything you do in the app
(shelves, favorites, notes, reading progress, saved searches, offline copies) stays in your
browser unless you export it.

## Find something

* Type words, a name or an identifier such as an ISBN in the search field. Accents, case and
  punctuation do not matter (`Targu Jiu` finds *Târgu Jiu*). If nothing matches, a likely
  correction is tried and shown.
* Filters (language, format, subject, decade, readable only) and sorting narrow the results.
  Editions of the same work are grouped; each result says where the match was found.
* *Advanced search* builds a query such as `title:"winter bees" author:Ana lang:ro year:1880..1890`.
* Your search words are not put in the address bar. *Copy shareable link* creates a link
  with the words and filters only when you ask for it. *Save this search* keeps it on this
  device.
* Keyboard: `/` focuses the search field; arrow keys move between result titles.

## Understand an edition

The edition page shows contributors and roles, other titles, related editions and
translations, identifiers, corrections, the source institution and provenance, the rights
statement and licence, accessibility information, every file with its size and SHA-256
checksum, and when the signed release was verified.

Actions appear only with a reason: when *Read*, *Save offline* or *Download* is not
available, the page says why (for example "Only readers of the holding institution may use
this file" or "This is a catalog record only; no file is held"). *Cite* produces plain text,
BibTeX, RIS or CSL JSON for the exact edition and release, with an optional page or
position. *Report an issue* prepares a text you can send to the curator; nothing is sent
automatically.

## Connections

Where the library offers them, **Connections** (in the menu, and on each edition page) shows how
the works, editions, people, institutions, subjects and quoted statements of a catalog connect.
Explore one at a time with *Show connections* and return with *Back*. Each connection says how it
was made: from the catalog record, quoted from the text, or inferred by the software, with its
confidence and whether a reviewer confirmed it. Inferred connections are leads to check, not facts.

## Read

* **Text and EPUB** reflow: choose text size, line spacing, line length and font. EPUB
  books keep their own structure; scripts and remote content in books are removed and never
  run.
* **PDF** pages are shown as images with selectable text. When a PDF has no structure tags,
  the reader says so.
* **Scans** are shown as images, never as text. The automatic OCR (which may contain errors)
  and the verified transcription are shown beside the image.
* *Compare side by side* aligns an edition with another one paragraph by paragraph, for
  example an original and its translation.
* Contents, find in this book, previous/next chapter or page, *Back to previous position*,
  bookmarks, highlights and notes are in the reader toolbar.
* Keyboard: `J`/`K` next/previous paragraph, `[`/`]` previous/next chapter or page, `/` find,
  `B` bookmark, `Esc` closes a panel.
* Every file is checked against the checksum published in the signed release before it is
  shown. If the check fails, the file is not shown.

Highlights and notes remember the exact passage, its context and the file version. If a
later version changes the passage, the note is re-attached when the passage is found, or
marked as no longer attached; it is never deleted.

## Offline

*Save offline* stores the edition's files on this device after verifying them, when the
rights allow offline copies (time-limited loans and restricted copies cannot be saved).
After the app has been opened once, it starts without a network connection and opens saved
editions. Browsers may clear offline storage; *My Library* can ask the browser to keep it.

## On a desktop computer

The desktop app opens libraries kept in folders: a copy on a USB drive or external disk, a copy
you restored, or a curator's workspace. For a copy that does not carry its own trusted reference,
choose the `trust.json` you received separately (not from the same drive) and use *Check this
copy*: every file is read and compared with the signed release before you read it, and a copy
that is not valid is not opened. Each library opens in its own window with the same reading
interface as the web. If you want to help, *Help preserve collections* keeps verified copies of
collections you choose on your computer, within the storage and data limits you set; you can pause
or stop at any time. See [apps/desktop/README.md](../apps/desktop/README.md).

## On a phone or tablet

The mobile app connects to a library's address (`https://`), lists its collections, searches them and
reads text editions; every file is checked against the library's published checksum first. Choose
*Save on this device* to keep an edition for reading without a connection; *On this device* lists what
you saved, how much space it uses, and *Check with the library* removes editions the library has
withdrawn. See [apps/mobile/README.md](../apps/mobile/README.md).

## Your data

*My Library* lists reading progress, favorites, shelves, offline copies, notes and saved
searches. You can export everything as JSON (offline copies are listed, not included),
export notes as Markdown, import a previous export, or delete everything this app stored in
the browser. See [PRIVACY.md](PRIVACY.md).

## Language and appearance

The interface opens in English. Choose *Română* in the header or in *Settings*; the choice is
remembered on this device. Book titles and texts always stay in their own language.
*Settings* offers light, dark, sepia and high-contrast themes (or the device setting) and a
reduced-motion option.

## Reporting a problem and following the decision

On an edition page, choose **Report an issue**, pick the kind of problem (a mistake in the
description, a rights concern or a privacy concern), describe it and, if you wish, add
evidence you can provide and a way to reach you. **Save report file** downloads a small
JSON file; send it to the collection's curator through a channel you trust. This library
node never collects reports online.

The report is also listed in **My Library → Your reports**. Once the curator has registered
it, **Check status** shows the decision and its public reason. If you disagree, write your
grounds and save a **review request**; send that file too. A different person decides the
review. Your contact details and evidence are in the file you send only, not stored in this
browser, and the library erases them from its case file after the case is closed.

If the library withdraws an edition you saved for offline reading, the saved copy is removed
from your device the next time the app reaches the library; your notes and highlights stay.
