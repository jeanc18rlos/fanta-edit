---
status: draft
date: 2026-12-02
owner: Jean Rojas
decisions: [0032, 0033]
---

# Hold many kinds of document in one project

## Problem

On 2026-12-02 the founder chose FNX as the stored source
([ADR 0032](../../docs/decisions/0032-return-to-fnx-source-and-export-plain-web.md),
[spec 0015](../0015-return-to-fnx-source-with-linked-images-and/spec.md))
and asked for the next step: defined formats for motion, prototypes, assets,
presentations and ebooks, so that one project can be many things and every
type of file in it is supported.

A project knows one kind of document today
([project-schema.md](../../docs/fanta/project-schema.md),
[capabilities.md](../../docs/fanta/capabilities.md)):

| Someone wants to make | What a project holds for it today |
| --- | --- |
| A screen or a layout | A page: `pages/<slug>/` with `page.json` (`id`, `name`, `order`) and its source |
| A presentation | Nothing. A page has no slide order, slide size or notes. Present mode is the prototype player |
| An ebook or a long document | Nothing. The capability guide describes no text that continues from one page to the next, and no EPUB export |
| An animation | Clips in one file for the whole project, `doc/motion.json`. A clip exports as MP4, GIF, PNG frames or Motion JSON |
| A prototype | `doc/flow_start.json`, `doc/flows.json`, `doc/presentation.json`, and interactions on nodes |
| A file Fanta did not write | It survives a save. Media is recognised by family in [`project/media.rs`](../../crates/fanta-format/src/project/media.rs) (images, video, audio, 3D models, fonts, SVG). Nothing says what Fanta can do with each type, or lists the files it does not know |

Three things follow.

**Nothing says what a page is for.** The editor, `fanta-check`, the export
menu and an agent all see a deck's slides as loose frames on a canvas.

**Motion and prototypes have files but no written format.** Their rows in
the schema page say only "Yes, as valid JSON". The list of diagnostic codes
has none for them, and
[`project/check.rs`](../../crates/fanta-format/src/project/check.rs) does not
read them, so `fanta-check` cannot report a clip or a flow that points at a
node that is gone.

**Each new facet added files of its own.** Motion came first, then the flow
start, the named flows and the presentation device, each as a new file under
`doc/` ([`doc.rs`](../../crates/fanta-doc/src/doc.rs)). Without a rule, the
next kind does the same. ADR 0032 says the storage of a design must not
change again before the first users, so the rule for adding a kind has to be
"add, never move".

## Goals

- One project holds designs, presentations and books side by side. They
  share the project's variables, components, assets and fonts.
- A person or an agent can tell what each document is from one field in one
  file, and can make a new one by writing files.
- Each kind has a written format: the files it adds, what `fanta-check`
  reports for it and what it exports to.
- Motion and prototypes get the same: a written format, and findings when
  they break.
- Every file in a project folder has a known status, and a report can list it.
- A later kind is one registry entry plus its own files. Nothing stored
  before it changes.

## Non-goals

- Changing how a design is stored. Spec 0015 and ADR 0032 own that. This
  spec only adds.
- A second layout language. Slides and book pages are laid out in FNX.
- Moving `doc/motion.json` or the prototype files (see Q2).
- Kinds beyond the first two. The founder also wants documents for editing
  image, video, audio and 3D (2026-12-02); social sets, print with bleed,
  email and websites are other candidates. Each is a later spec that uses
  R4. This spec only has to leave room for them (A4, Q8).
- Book typography beyond flowing text: hyphenation, footnotes, widow
  control, indexes.
- Importing PowerPoint, Keynote, Word, EPUB or InDesign files.
- Template rules and Fill mode, the agent's prompts and evals (spec 0014),
  and anything in the cloud.

## Requirements

Kinds:

- **R1.** Every page has one kind: the field `kind` in
  `pages/<slug>/page.json`. A header without the field is a `design`, and no
  writer adds the field to a design.
- **R2.** This spec defines three kinds: `design`, `deck` and `book`. One
  project may hold pages of all three. They share the project's variables,
  components, assets and fonts, and everything a kind lays out is FNX with
  one element set.
- **R3.** A project that holds only designs must be written byte for byte as
  spec 0015 writes it. No file that exists today moves, is renamed or
  changes meaning.
- **R4.** A kind is one entry in one registry: its name, the header fields
  it adds, its rules and its exports. The loader, the writer, `fanta-check`,
  the headless engine, the MCP tools, the web export and the editor should
  read that entry and not test for a kind's name anywhere else.
- **R5.** A page whose kind this build does not know must be left out with
  the finding `kind.unknown` and never touched by a save, as
  `design.unavailable` does today. The rest of the project opens.

Deck:

- **R6.** A deck is an ordered list of slides. Each slide is a top-level
  frame of the page. Every slide has the deck's slide size, which the header
  stores once. Slide order is the order of those frames in the source.
- **R7.** A slide may carry speaker notes as plain text, and a transition to
  the next slide. Motion clips and prototype interactions work on a slide as
  on any frame.
- **R8.** Present mode must play a deck from the keyboard: next, previous,
  first slide, jump to a slide, and exit with the editor's viewport restored.
- **R9.** A deck must export to PDF with one page per slide, and to the web
  export as a page that presents the same way.

Book:

- **R10.** A book is an ordered list of chapters and one page setup: the
  page size, the margins, and the frames that repeat on every page (a
  running head, a page number).
- **R11.** A chapter's text is stored once, in a file of its own (see Q3),
  and flows through as many pages as it needs. Page breaks are computed and
  never stored, except a break the author puts in. Adding a paragraph must
  change no other file.
- **R12.** A book may hold fixed pages between chapters: a cover, a
  full-page image, a designed spread. A fixed page is an ordinary frame.
- **R13.** A book must export to PDF with the computed pages, and to EPUB
  with reflowable chapters, a table of contents built from the headings, the
  project's fonts and its images.
- **R14.** One layout function computes a book's pages. The editor, the
  headless engine and the cloud worker must produce the same page breaks for
  the same book.

Motion and prototypes:

- **R15.** The schema page must describe `doc/motion.json`,
  `doc/flow_start.json`, `doc/flows.json` and `doc/presentation.json` field
  by field, and `fanta-check` must validate each of them.
- **R16.** A clip track, a flow or an interaction that names a node, a page
  or a variable the project does not hold must be a finding that names the
  file and the id. It must not stop the project from opening, and a save
  must keep the entry.
- **R17.** The headless engine and the MCP tools must list every export a
  project can produce (for each page by its kind, for each clip and for each
  flow) and run each one.

Files of every type:

- **R18.** Every file under a project root has one of four statuses:
  **source** (Fanta reads and writes it), **asset** (Fanta reads it and
  never changes it), **generated** (Fanta writes it and never reads it as
  input) or **other** (Fanta neither reads nor changes it). `fanta-check`
  must be able to list every file with its status.
- **R19.** A save must never delete, rename or rewrite an asset or a file
  with the status "other".
- **R20.** The media registry must say, for each type it knows, what Fanta
  does with it: show it, place it as a node, play it, import it into
  editable nodes, export to it. A type it does not know is "other": listed,
  and not an error.

Tools, editor and docs:

- **R21.** `fanta-check` must check each kind's rules: no finding on a valid
  sample project of each kind, and the hostile-edit corpus gains cases for
  decks, books, motion and flows.
- **R22.** `get_editor_state` must name each page's kind, an agent must be
  able to create a page of a kind through the MCP tools, and the project
  guide seeded into new projects must give one way to write each kind by
  hand.
- **R23.** The editor must show each page's kind, offer the kinds when a
  page is created, and open a deck with its slide list and a book with its
  chapter list. A command that does not apply to a kind is disabled and says
  why. It is never hidden.

## Acceptance criteria

- **A1 (R1, R3).** Given `crates/fanta-format/tests/corpus/pristine` and
  `docs/samples/auth-wizard`, when each is loaded and saved, then every file
  is byte-identical to what spec 0015's writer produces, and no `page.json`
  has a `kind`.
- **A2 (R1, R6).** Given a page with three top-level frames of one size,
  when someone adds `"kind": "deck"` and the slide size to its `page.json`
  by hand, then the project opens, the page lists three slides in source
  order and `fanta-check` reports nothing.
- **A3 (R2).** Given a project with a design, a deck and a book that all use
  one colour variable, when the variable changes, then all three change.
- **A4 (R4, R5).** A test registers a kind the build does not ship, and the
  loader, `fanta-check` and the export list handle it. Given a page with
  `"kind": "poster"` in a build without that entry, when the project is
  opened and saved, then the finding is `kind.unknown` and the page's folder
  is byte-identical.
- **A5 (R6, R7, R21).** Corpus cases for a deck (a top-level text node, a
  slide of another size, notes for a slide that does not exist) each produce
  a finding that names the file and the node.
- **A6 (R8).** In present mode on a five-slide deck, Right, Right, Left and
  Home show slides 2, 3, 2 and 1. Escape exits and the viewport is where it
  was.
- **A7 (R9).** The PDF of that deck has five pages of the slide size. Its
  web export opens on slide 1, and Right shows slide 2.
- **A8 (R10, R11).** Given the sample book, when a paragraph is added to one
  chapter's file, then the book has more lines, and `git status` shows one
  changed file.
- **A9 (R11, R12).** A break the author adds moves the next paragraph to a
  new page. A fixed cover page between two chapters keeps its place when the
  text before it grows.
- **A10 (R13).** The EPUB of the sample book passes `epubcheck`, its table
  of contents lists the chapter headings and it carries the project font.
  The PDF has the page count the editor shows.
- **A11 (R14).** The editor and the headless engine report the same page
  count and the same first words on every page of the sample book, checked
  against one golden file.
- **A12 (R15, R16).** Given a node that a clip animates and that a flow
  starts from, when the node is deleted by hand, then the project opens,
  `fanta-check` reports two findings with their file and id, and after a
  save `doc/motion.json` and `doc/flows.json` still hold the entries.
- **A13 (R17).** For a project with a deck, a book, a clip and a flow, the
  headless engine lists PDF for the deck, PDF and EPUB for the book, the
  clip's exports and the flow's web export. Each one runs and writes a file,
  or names what it needs (the MP4 needs `ffmpeg`).
- **A14 (R18, R19, R20).** Given a `.psd`, a `notes.txt` and an `.mp4` put
  into a project by hand, `fanta-check --json` lists the first two as
  "other" and the third as a video asset with what Fanta does with it. After
  a save the three files are byte-identical.
- **A15 (R22).** `get_editor_state` on the project of A3 names three kinds.
  An agent that follows the seeded guide writes a new deck by hand, and it
  opens with no finding.
- **A16 (R23).** New page offers three kinds. In a deck, a command that does
  not apply is disabled and its tooltip says why.

## Open questions

Each has a draft answer. The requirements above assume the drafts.

- **Q1.** Are the deck and the book both in this spec? Draft: yes, built in
  that order. A deck is close to a page. A book needs flowing text, the
  largest new piece, so its tasks come second and can ship later.
- **Q2.** Are motion and prototypes kinds, or parts of any page? Draft:
  parts of any page. Their files stay under `doc/`, because ADR 0032 says
  the stored format must not change again. A video with several scenes and a
  soundtrack would be a later kind.
- **Q3.** Where does a chapter's text live? Draft: one Markdown file per
  chapter in the book's folder, linked by path as
  [ADR 0033](../../docs/decisions/0033-link-images-and-fonts-by-project-path.md)
  links images. People and agents already write Markdown. The other option
  is FNX `Text` elements: one language, but long text is hard to write by
  hand in it.
- **Q4.** Is a kind a field of a page, or does each kind get a top-level
  folder (`decks/`, `books/`)? Draft: a field of a page. Nothing moves, and
  the files keep the word "page". The editor may call it a document.
- **Q5.** Which exports must the first version have? Draft: PDF and web for
  a deck, PDF and EPUB for a book. PowerPoint export waits for a customer
  who asks for it.
- **Q6.** "Every type of file is supported": for which types must Fanta do
  more than keep and list them? Draft: the types the media registry knows
  today (images, video, audio, glTF models, fonts, SVG), plus the chapter
  text of Q3. Photoshop, Illustrator, Word and PowerPoint files are "other"
  until someone needs an importer.
- **Q7.** Does spec 0015 wait for this one? Draft: no. This spec adds files
  and one optional field, so spec 0015's T6 can merge first. If Q2 or Q4
  gets the other answer, files move, and then this spec has to be accepted
  before T6.
- **Q8.** Which kind comes after the deck and the book? The founder wants
  image, video, audio and 3D editing in the same app. Draft: each gets its
  own spec. This one proves with A4 that a new kind moves nothing, and
  leaves the order to those specs.

## Changes after acceptance

- None.
