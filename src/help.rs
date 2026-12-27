//! Built-in help catalog (Deno `help.ts`).

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageGroup {
    Commands,
    Model,
    Concepts,
}

impl PageGroup {
    pub fn as_str(self) -> &'static str {
        match self {
            PageGroup::Commands => "commands",
            PageGroup::Model => "model",
            PageGroup::Concepts => "concepts",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct HelpSection {
    pub heading: &'static str,
    pub body: &'static str,
}

const TRACKED_AUTHOR: HelpSection = HelpSection {
    heading: "Tracked author",
    body: r#"Tracked edits use the name set with `lq init --author-name <name>`. If several
saved IDs match your name or a new ID is already in use, lq stops before writing
and names the problem. See `lq help tracked-changes` for how to resolve this."#,
};

#[derive(Clone, Copy, Debug)]
pub struct FurtherReading {
    pub page: &'static str,
    pub hint: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct HelpPage {
    pub id: &'static str,
    pub title: &'static str,
    pub sections: &'static [HelpSection],
    pub further_reading: &'static [FurtherReading],
}

pub fn reach_of(id: &str) -> &str {
    id.rsplit_once('/').map(|(_, r)| r).unwrap_or(id)
}

pub fn group_of(id: &str) -> Option<PageGroup> {
    if id == "home" {
        return None;
    }
    let prefix = id.split_once('/').map(|(g, _)| g)?;
    match prefix {
        "commands" => Some(PageGroup::Commands),
        "model" => Some(PageGroup::Model),
        "concepts" => Some(PageGroup::Concepts),
        _ => None,
    }
}

pub fn alias_of(id: &str) -> Option<&str> {
    if group_of(id) == Some(PageGroup::Commands) {
        Some(reach_of(id))
    } else {
        None
    }
}

pub static HELP_PAGES: &[HelpPage] = &[
    HelpPage {
        id: "home",
        title: "built-in help home and page map",
        sections: &[
            HelpSection {
                heading: "",
                body: r#"lq is a standalone CLI for parsing, querying, and mutating LyX documents (`.lyx` files):

1. Parse: reads a `.lyx` file into a Concrete Syntax Tree (CST).
2. Query: queries the CST with a CSS-like selector engine to find specific nodes.
3. Mutate: applies `set`, `delete`, `insert`, or `undo` to the matched nodes.
4. Serialize: converts the modified CST back into a `.lyx` file with lossless fidelity."#,
            },
            HelpSection {
                heading: "Help and version",
                body: r#"- `lq help`: this page and the page map below.
- `lq help <page>`: open one help page, such as `lq help cst` or `lq help read`.
- `lq <command> --help`: the same page as `lq help <command>`.
- `lq help --rich=auto|always|never`: control ANSI styling; the default is `auto`.
- `lq --version` or `lq -V`: print the lq version."#,
            },
            HelpSection {
                heading: "Argument syntax",
                body: r#"- Flags are typed. A boolean flag takes no value. Unknown flags and extra arguments are errors.
- Pass `--` before positional arguments that look like flags (such as `--help`, `---`, or `-h`). Negative numbers such as `-0.0292` work without `--`."#,
            },
        ],
        further_reading: &[],
    },
    HelpPage {
        id: "model/guarantees",
        title: "the design guarantees behind lq",
        sections: &[
            HelpSection {
                heading: "Concrete fidelity",
                body: r#"lq is built on a "Lossless DOM" architecture. It parses `.lyx` files into a Concrete Syntax Tree (CST) rather than discarding source boundaries in an abstract model. For supported input, `serialize(parse(text))` is lossless. Text-node boundaries, inline properties, change markers, insets, and header structure are therefore meaningful data. Perfectly valid but idiosyncratic LyX formatting (such as trailing whitespace in specific tags or exact newline placement) is preserved exactly for the content lq parses.

An intentional mutation may reserialize the file, and LyX may later normalize cosmetic conventions that lq does not enforce — the 500-char column limit, punctuation newlines, font/change delta optimization. On Windows, LyX writes CRLF, while lq always serializes with LF line endings. Those are purely cosmetic: LyX reads the file without issue, and the result is a formatting-only diff, not structural corruption."#,
            },
            HelpSection {
                heading: "LyX format authority and lq policy",
                body: r#"The LyX writer and reader are authoritative for what a valid `.lyx` file can store: flat change regions, header shape, inset placement, and serialization constraints.

lq follows official LyX as closely as possible. A deviation is justified only when it is a better design in lq's CLI context than in the LyX GUI — such as selector scoping, rejected tracked text visibility, JSON responses, and explicit refresh outcomes. LyX GUI preferences are therefore not automatically lq's command contract, as long as the resulting file remains valid LyX syntax."#,
            },
            HelpSection {
                heading: "Ownership of the document pipeline",
                body: r#"lq owns `.lyx` parsing, selection, mutation, and serialization. LyX owns document creation, import/export, LaTeX processing, and PDF generation. Disk is the primary integration surface.

The lossless parser preserves raw LaTeX as opaque payloads. Preview and Outline can inspect saved Formula or ERT text for display and reference auditing. LyX and its export tools process LaTeX."#,
            },
            HelpSection {
                heading: "Commit and outcomes",
                body: "Document mutations validate flags, selectors, schema context, and tracking boundaries before committing the file. Before writing, lq locks the file and checks that it still matches the revision it read, failing without overwriting if another save won the race. A hard error has a non-zero exit status and does not commit a partial mutation. A successful JSON response may contain warnings: warnings are non-fatal diagnostics, not proof that the operation failed. Refresh confirmation is a separate outcome from dispatch; an unconfirmed refresh can follow a successfully written file.",
            },
            HelpSection {
                heading: "Core and built-in validation",
                body: r#"Built-in insets (such as `Formula` or `Note`) and inline properties (such as `change_inserted`) are recognized everywhere, regardless of document class.
- Core CST guards: `document`, `body`, and `header` cannot be mutated directly.
- Malformed `--raw-file` syntax that does not parse as valid LyX is rejected entirely.
- Unknown inset types in a raw payload produce a warning but do not block the insertion, because LyX's reader is permissive about inset names. lq checks against a hardcoded registry of inset types (sourced from LyX's inset definitions), because no inset type is defined by a document class.
- Inline properties: unknown property keys are rejected with the list of valid alternatives."#,
            },
            HelpSection {
                heading: "Document-class validation",
                body: r#"Document-class constructs are validated against the `.layout` file selected by the header's `\textclass`; these checks are skipped when no layout files can be found. `insert` is the only mutation that creates new structure, so it validates what it adds. Valid values for a document come from `lq schema`.
- Layout name: an unrecognized layout is rejected with the list of valid alternatives.
- Context boundaries: document layouts (e.g. `Section`) cannot be inserted inside insets (e.g. `Foot`); `Plain Layout` is the normal layout inside insets, and insets must sit inside a layout rather than at the body level.
- Cross-class: layouts from another document class (e.g. `Frame` in an `article` document) are rejected."#,
            },
        ],
        further_reading: &[
            FurtherReading {
                page: "model/cst",
                hint: "concrete structure and losslessness",
            },
            FurtherReading {
                page: "concepts/insets",
                hint: "format boundaries",
            },
            FurtherReading {
                page: "commands/schema",
                hint: "valid values for a document class",
            },
            FurtherReading {
                page: "concepts/tracked-changes",
                hint: "flat change regions",
            },
            FurtherReading {
                page: "concepts/mutations",
                hint: "validation and commit guarantees",
            },
            FurtherReading {
                page: "concepts/state-scope",
                hint: "state and undo snapshots",
            },
        ],
    },
    HelpPage {
        id: "model/cst",
        title: "concrete syntax tree: nodes, scale, and losslessness",
        sections: &[
            HelpSection {
                heading: "CST nodes",
                body: r#"lq parses a `.lyx` file into a Concrete Syntax Tree (CST): a tree of concrete nodes rather than a normalized abstract document. The CST preserves LyX-specific structure and text boundaries needed for lossless serialization.

`Node` is lq's basic unit of structure and selection. A node is a concrete piece of the parsed LyX source with one owner and one position in its parent's children. Nodes vary in size. Some are atomic, down to a single property line — so a change region or inline-style span (a run delimited by property markers) spans several nodes. Others are nested:

- a layout block holds a paragraph-sized mixture of text, properties, insets, and tracked regions;
- an inset block holds metadata plus nested layout blocks, so selecting the inset and selecting its child layout are deliberately different operations.

This is why selecting a node is also choosing the size and kind of the proposed change. Most commands take a selector to select nodes, then apply their operation at that node's scale.

A literal line or text fragment is represented by one text node. The parser splits text at every state boundary, so a text node never straddles an inline property or tracked-change transition — text surrounding `emph on`, `emph default`, `change_deleted`, or `change_inserted` is therefore represented as separate text nodes. That gives lq a safe, fine-grained unit without inventing arbitrary character-range nodes: formatting and change regions are runs of whole nodes, not character ranges inside one text node.

Structure is atomic, but content is not: text-node content can be edited at substring level. `set --find` replaces a substring inside text, and `insert split-after` divides a block at a text occurrence. The resulting rule is: select a node for structure, use a substring operation (such as `--find` or `split-after`), and use state predicates to select the relevant run of nodes."#,
            },
            HelpSection {
                heading: "Node scale and contents",
                body: r#"Each entry below names a node kind by tag, what it contains, and what that scale is for:

```text
document
  LyX source: \begin_document ... \end_document
  Contains:   the complete parsed file, including header and body.
  Use for:    inspect or serialize the whole document; do not mutate it
              directly.

Structural container (body, header, or another block container)
  LyX source: \begin_header ... \end_header, \begin_body ... \end_body
  Contains:   ordered child nodes; body holds layout siblings, header holds
              document properties.
  Use for:    understand ownership or inspect a subtree; core containers
              are protected from direct mutation.

layout[Standard], layout[Section]
  LyX source: \begin_layout Section ... \end_layout
  Contains:   a paragraph or heading's direct text, inline property markers,
              tracked regions, and inline inset blocks.
  Use for:    replace a paragraph, delete a paragraph, insert paragraph
              content, or anchor a section range.

inset[Foot], inset[Formula], inset[CommandInset citation]
  LyX source: \begin_inset Foot ... \end_inset
  Contains:   inset metadata and, for text insets, nested layout blocks; an
              inset may be atomic for tracking even when its prose is nested.
  Use for:    inspect, insert, or delete the whole inset; target a child
              layout for tracked prose edits.

text (a run such as "The quick " between property markers)
  LyX source: plain text with no marker.
  Contains:   literal text, which may be prose, raw inset payload, preamble
              data, file # comments, or metadata text depending on its owner.
  Use for:    inspect a precise run, or use --find / state predicates for
              surgical content work.

property[textclass], property[family], property[change_inserted]
  LyX source: \textclass article, \family roman, \change_inserted 1 <ts>,
              \language english
  Contains:   one LyX state or document property plus its optional value;
              change/style markers delimit neighboring runs.
  Use for:    inspect or edit one property value, or understand the state
              transition around text.
```"#,
            },
            HelpSection {
                heading: "Line-level classification",
                body: r#"A node's kind is decided line by line:

- a line starting with `\begin_` or `\end_` opens or closes a structural block;
- a line starting with `\<word>` is a property — unless the word is `index`, `branch`, or `modules`, which are block forms;
- every other line is a text node;
- inside an opaque block (`preamble`, `Formula`, `ERT`) every line is a text node until its matching `\end_` line. An embedded `\SpecialChar` token, for example, stays inside a text node rather than becoming a property."#,
            },
            HelpSection {
                heading: "Document structure and nesting",
                body: r#"An apparent paragraph is usually not one text node. It is a layout block where ordinary layouts are siblings under the document body, so a `Section` heading and the `Standard` paragraphs that follow it sit side by side at the same depth, not as parent and child. The tree may look like this:

```text
document
    block document
        block header
            ...
        block body
            layout[Section]
                text "Introduction"
            layout[Standard]
                text "A paragraph with "
                property[emph] on
                text "emphasis"
                property[emph] default
                property[change_deleted] <author timestamp>
                text "rejected wording"
                property[change_inserted] <author timestamp>
                text "replacement wording"
                property[change_unchanged]
                inset[Foot]
                    text "status collapsed"
                    layout[Plain Layout]
                        text "footnote prose"
            layout[Standard]
                text "A second paragraph"
```

Selecting the layout sees the paragraph as a mixed structural unit; selecting `text` sees only text runs; selecting `property` sees a single state entry; selecting the footnote inset sees the whole inset; and selecting its `Plain Layout` sees the prose unit inside it."#,
            },
        ],
        further_reading: &[
            FurtherReading {
                page: "concepts/selectors",
                hint: "selecting node scales",
            },
            FurtherReading {
                page: "concepts/mutations",
                hint: "every-match mutation rules",
            },
            FurtherReading {
                page: "concepts/insets",
                hint: "nested and atomic structures",
            },
            FurtherReading {
                page: "commands/schema",
                hint: "valid values for each node tag",
            },
            FurtherReading {
                page: "commands/read",
                hint: "inspect CST nodes",
            },
            FurtherReading {
                page: "model/guarantees",
                hint: "lossless fidelity",
            },
            FurtherReading {
                page: "concepts/tracked-changes",
                hint: "change regions as node runs",
            },
        ],
    },
    HelpPage {
        id: "concepts/state-scope",
        title: "local and global state selection",
        sections: &[
            HelpSection {
                heading: "State",
                body: r#""State" is lq's persistent bookkeeping for a working area: configuration, Preview's image cache, and undo snapshots, all stored under a `.lq` directory (the state root).

```text
<state root>/.lq/config.json    # lq configuration
<state root>/.lq/cache/raster/  # rasterized figures cached by Preview
<state root>/.lq/undo/          # mutation snapshots used to restore the last edit
```

State selection starts at the current working directory: the nearest ancestor containing a `.lq` directory supplies local `config.json`, `cache/raster/`, and `undo/`. A manually created empty `.lq` is enough to activate local defaults. If no project marker exists, lq uses the global `~/.lq` directory in the user's home folder; the home directory itself is not treated as a local project marker.

Local and global state are strictly separated: each scope owns its own `config.json`, `cache/raster/`, and `undo/`, with no merging, sharing, or fallback between them."#,
            },
            HelpSection {
                heading: "Saved source lines",
                body: r#"Run `lq init --source-lines on` to include one-based `line` values in applicable JSON results. Each value locates its node or occurrence in the saved `.lyx` file. Use the result's `file` when present and the input file otherwise. Mutation results refer to the revision just written."#,
            },
            HelpSection {
                heading: "Supporting-state behavior",
                body: r#"The image cache and undo snapshots are conveniences, not the document. Neither can change a command's results:

- Preview image cache: Preview caches rasterized figures as PNGs so repeated renders skip conversion. A miss or cache failure simply re-converts the figure. Use `lq init --max-cache-entries <n>` to cap or disable it.
- Undo snapshots: snapshot undo (`lq undo <file>`) restores the last mutation. If the edit succeeds but its snapshot cannot be saved, the result includes a warning with the undo directory to check. Use replay undo (`lq undo <file> <selector>`) when the file changed externally since the snapshot (`lq help undo`)."#,
            },
        ],
        further_reading: &[
            FurtherReading {
                page: "model/guarantees",
                hint: "state and mutation guarantees",
            },
            FurtherReading {
                page: "commands/init",
                hint: "configuration options",
            },
            FurtherReading {
                page: "commands/undo",
                hint: "snapshot scope",
            },
        ],
    },
    HelpPage {
        id: "concepts/non-output",
        title: "non-output insets hidden from PDF",
        sections: &[
            HelpSection {
                heading: "Content hidden from PDF",
                body: r#"LyX keeps `Note Note`, `Note Comment`, and inactive branches in the saved file and leaves them out of document output such as PDF. An inverted branch contributes output when its branch is deselected. `Note Greyedout` and active branches contribute output.

Bare `text`, `:contains()`, `lq find`, `set --find`, and `insert split-after` skip hidden prose by default. Structural selectors include hidden insets and their contents in saved-file order, and generated `at` addresses use full saved-file order. `:change()` and `:property()` inspect hidden source by change state or style."#,
            },
            HelpSection {
                heading: "Including hidden prose",
                body: r#"For a prose search or substring edit, opt in with `:note` or an explicit `inset[Note ...]` path, and include an inactive branch with `inset[Branch <name>]`. For nested hidden insets, include each enclosing inset: `inset[Branch draft] inset[Note Note] layout[Plain Layout]` reaches a private note inside the inactive `draft` branch.

Each comma-separated selector group opts in separately (`lq help selectors`), including in `lq find --scope`."#,
            },
        ],
        further_reading: &[
            FurtherReading {
                page: "concepts/selectors",
                hint: "selector filters and scope",
            },
            FurtherReading {
                page: "concepts/insets",
                hint: "note structure and metadata",
            },
            FurtherReading {
                page: "commands/read",
                hint: "inspect visible and hidden content",
            },
            FurtherReading {
                page: "commands/find",
                hint: "search prose with --scope",
            },
            FurtherReading {
                page: "commands/insert",
                hint: "note-aware split operations",
            },
            FurtherReading {
                page: "commands/dump",
                hint: "lossless CST view",
            },
            FurtherReading {
                page: "commands/outline",
                hint: "headings and tables in scope",
            },
            FurtherReading {
                page: "concepts/tracked-changes",
                hint: "tracked changes in hidden content",
            },
        ],
    },
    HelpPage {
        id: "concepts/insets",
        title: "inset structure, atomicity, and data",
        sections: &[
            HelpSection {
                heading: "Inset data",
                body: r#"Insets are structural blocks. An inset that can hold prose — text under a nested layout — is called a text inset. Text directly under an `inset` block is inset data: it carries no change or style state (`:change()`/`:property()` never match it) and no tracked change markers.

Inset data has two kinds:

- raw LaTeX inside a display `Formula` or `ERT` is opaque string data instead of CST properties or layouts: the LaTeX layer is not parsed while editing the LyX file, and each line is a text node (`lq help cst`).
- parameters and structural lines — `CommandInset` parameters such as `LatexCommand`, `key`, `reference`, and `name`, structural lines such as a tabular's column alignment, and Float/Branch/Box metadata — are document data."#,
            },
            HelpSection {
                heading: "Working with insets",
                body: r#"- Data: seen by bare `text` and `:contains()`; edited by `--find` on the inset itself (with tracking off). Selectors test presence only, so a `:not()` inner selector also matches data.
- Collapsible vs inline insets (`status` rule): insets carrying a `status` parameter line (such as `Foot`, `Note`, `Float`, `Branch`, `Box`, and `ERT`) are collapsible; insets without one (such as `CommandInset ref`, `CommandInset citation`, `CommandInset label`, `Formula`, `Graphics`, `Caption`, `Script`, and bare `Tabular` cells) are inline. `lq read --text-only` and `lq table` report the two kinds differently (`lq help read`, `lq help table`).
- From a surrounding layout, `set --find` and `insert split-after` skip nested collapsible insets. Both can search a caption, superscript/subscript, or bare table cell within the target. Each match must fit within one paragraph and stay on one side of any nested inset.
- Select `inset[Foot]` or `inset[Foot] layout[Plain Layout]` to edit footnote prose with `set --find` or `insert split-after`. For a full paragraph edit, select the inner layout.
- An inline formula is a whole-inset unit: `\begin_inset Formula $...$` keeps its payload on the opening line, not in text nodes, so `--find` cannot reach it and `--replace-all` rewrites only the children, not that line. Replace it with `delete` + `insert --formula` (or `table set` inside a table).
- Display formulas and `ERT` insets store raw lines as text nodes, so untracked `set --find` targets `inset[Formula]` or `inset[ERT]` within one line; for tracked edits, replace the whole inset with `delete` + `insert`."#,
            },
            HelpSection {
                heading: "Atomic tracking on insets",
                body: r#"- Tracked whole-inset operations stay atomic: deletion and insertion markers wrap the whole inset in the layout that carries it, never inside its metadata.
- An inset nested directly under another inset (for example, a `Text` inset inside a `Tabular` cell) has no layout to carry deletion markers, so a tracked deletion of it is rejected."#,
            },
        ],
        further_reading: &[
            FurtherReading {
                page: "model/cst",
                hint: "block and child structure",
            },
            FurtherReading {
                page: "concepts/mutations",
                hint: "every-match mutation rules",
            },
            FurtherReading {
                page: "commands/insert",
                hint: "inset generation helpers",
            },
            FurtherReading {
                page: "commands/set",
                hint: "tracked versus untracked inset edits",
            },
            FurtherReading {
                page: "concepts/tracked-changes",
                hint: "atomic tracking rules",
            },
            FurtherReading {
                page: "commands/delete",
                hint: "whole-inset deletion",
            },
            FurtherReading {
                page: "concepts/non-output",
                hint: "non-output insets hidden from PDF",
            },
            FurtherReading {
                page: "concepts/selectors",
                hint: "inset selectors",
            },
        ],
    },
    HelpPage {
        id: "concepts/mutations",
        title: "every-match mutation rules and safety",
        sections: &[HelpSection {
            heading: "Every match is edited",
            body: r#"The mutation commands are `set`, `delete`, `insert`, `undo`, and `table`.

A mutation applies to every node matched by its selector. `insert` duplicates its payload for every match. `set` and `delete` can affect the entire document if the selector is too broad. Replay undo reverts the current author's tracked changes that are direct children of each matched block.

`table` mutations are the exception: they need exactly one grid.

When `set`, `delete`, or `insert` matches more than one node, the command proceeds and includes a blast-radius warning. Multi-node replay undo reports how many matched blocks had reverted changes.
A mutation whose selector matches nothing is a hard error: it exits non-zero and writes nothing.
To avoid surprises, check the selector's match count before mutating with `read --count`."#,
        }],
        further_reading: &[
            FurtherReading {
                page: "model/guarantees",
                hint: "validation and commit guarantees",
            },
            FurtherReading {
                page: "concepts/selectors",
                hint: "selector reach and scoping",
            },
            FurtherReading {
                page: "concepts/tracked-changes",
                hint: "reviewable mutation behavior",
            },
            FurtherReading {
                page: "commands/undo",
                hint: "snapshot undo and replay undo",
            },
            FurtherReading {
                page: "commands/set",
                hint: "tracked replacement",
            },
            FurtherReading {
                page: "commands/delete",
                hint: "tracked deletion",
            },
            FurtherReading {
                page: "commands/insert",
                hint: "tracked insertion",
            },
            FurtherReading {
                page: "commands/table",
                hint: "one grid per mutation",
            },
        ],
    },
    HelpPage {
        id: "concepts/tracked-changes",
        title: "change regions and tracked behavior",
        sections: &[
            HelpSection {
                heading: "Tracked changes",
                body: r#"Tracked changes record each mutation as a reviewable edit attributed to the configured author:

- `set`: marks the old text as `change_deleted` and the new text as `change_inserted`;
- `delete`: marks the selected content as `change_deleted`;
- `insert`: marks the new content as `change_inserted`;
- replay undo: removes the configured author's tracked change markers.

These markers are LyX properties. They delimit tracked regions — runs of text in one change state. A marker value records an author ID and timestamp: `\change_<type> <author ID> <timestamp>`.

LyX keeps one active change per position, so a region closes at the next marker; `change_unchanged` ends the open region and returns to current text.

A tracked mutation also adds or updates the document header's tracking state and author table. A document needs a header to receive tracked changes (`TRACKING_HEADER_MISSING`)."#,
            },
            HelpSection {
                heading: "Which changes belong to you",
                body: r#"Set your name with `lq init --author-name Alex`. Check saved names and IDs with `lq read <file> "header property[author]"` and see their changes with `lq outline <file> change`.

- One saved ID matches your name. Tracked edits and replay undo use that ID, including legacy or negative IDs. A record with a trailing email address is still usable. Conflicting names recorded on one ID make that ID unusable.
- Several IDs match (`AMBIGUOUS_AUTHOR`). lq cannot tell which changes belong to you. It lists the IDs and stops both operations, regardless of their order in the header.
- No ID matches. Replay undo leaves the document alone. A tracked edit calculates the same ID for your name across documents using LyX's calculation with an empty email. If an author record or an existing change already uses that ID (`AUTHOR_ID_COLLISION`), lq stops. It never tries another ID.

If lq stops, the document and its previous undo snapshot remain intact. Choose a distinct name for future edits, for example `lq init --author-name Alex1`. A new name gives you no access to earlier changes. You can also review and accept or reject the relevant changes in LyX, then save. LyX omits author records once the document has no changes by that author. Check the saved IDs again before retrying."#,
            },
            HelpSection {
                heading: "Locating tracked changes",
                body: r#"Tracked changes split text into three regions: `current`, `inserted`, and `deleted`. `:change(current|inserted|deleted)` selects nodes by region:

- `current` + `inserted` = accepted text (the document with changes accepted);
- `current` + `deleted` = the document with all changes rejected;
- `deleted` = rejected text (`deleted` + `inserted` = the change itself)."#,
            },
            HelpSection {
                heading: "Reading tracked changes",
                body: "By default, `read` and `dump` output annotate tracked text with its change status, and `--text-only` emits inline change markers (`\\change_deleted{...}` / `\\change_inserted{...}`) so the three regions stay distinguishable. Non-output insets (private notes and inactive branches) follow the non-output visibility rule (`lq help non-output`).",
            },
            HelpSection {
                heading: "Editing tracked text",
                body: r#"`set --find` and `insert split-after` search accepted text (`current` + `inserted`) by default. Add `:change(deleted)` to the selector to target rejected text (`deleted`).

When replacing unchanged prose, tracked `set --find` shows the insertion before the deletion, as in LyX Replace All. This applies whether you select the paragraph, the table cell or the text itself. Plain `set`, `set --replace-all` and `table set` keep the deletion first.

Tracked changes are flat: LyX cannot represent one change region nested inside another. A replacement targeting text inside `change_deleted` preserves the rejected text and inserts the replacement as an adjacent tracked change instead of nesting it inside the deleted region. The rejected region keeps its original author, so another author's replay undo removes only their own adjacent insertion and cannot silently resurrect the rejection.

When a replacement instead targets text inside another author's `change_inserted` region, the consumed insert becomes the editor's deletion — matching LyX, which overwrites the insert's attribution at edit time. Replaying that deletion restores the consumed text as plain current text, so the original author's later replay in the same span can re-add text.

Tracked `set` keeps the common beginning and end of the old and new text outside the change marks. An identical `--find` replacement marks the full phrase for review. Plain `set` keeps existing deletions and preserves insets. With `--replace-all`, existing insets are also marked for deletion."#,
            },
            HelpSection {
                heading: "Tracked deletions",
                body: "A tracked whole-layout `delete` follows the same per-position model as text: adjacent same-author deletions merge into one region, already-deleted content keeps its original author (never reattributed), and inline properties are folded inside the deleted region so rejecting the change restores the original formatting. A paragraph deleted through its last position ends inside the region with no trailing closer — the byte-exact form LyX itself writes. A layout with no trackable content (only font properties or an empty change region) is rejected with `TRACKING_ERROR` — there is nothing for a marker to wrap; disable tracking to remove such a layout.",
            },
            HelpSection {
                heading: "Table tracking",
                body: r#"Tables keep two marks. Row and column structure uses the `change=` attribute on `<row>` / `<column>`. Cell prose uses ordinary `\change_*` inside the cell. Replay undo on the grid reverts `change=`; replay undo on a cell layout reverts `\change_*`."#,
            },
            HelpSection {
                heading: "Non-trackable surfaces",
                body: r#"Change markers (`\change_*`) are only valid inside a layout's text. Inset metadata cannot carry those markers — a table's column alignment line, for example, is tabular XML, not a layout.

With tracking on, a mutation targeting preamble lines, `#` comments, header text, or inset metadata is rejected with `TRACKING_ERROR`; disable tracking for those surfaces or target a layout's text instead.

Property nodes are not trackable as standalone targets: LyX tracks changes on character positions, not on inline properties or header values, and a change region containing no text is discarded on read. With tracking on, deleting a property node is rejected with `TRACKING_ERROR` — target the text the property formats (`layout[Standard] text:property(emph)`) instead. `set` on a property value is a plain untracked edit (LyX does not track formatting or header edits) and stays available."#,
            },
        ],
        further_reading: &[
            FurtherReading {
                page: "model/guarantees",
                hint: "LyX format constraints",
            },
            FurtherReading {
                page: "concepts/selectors",
                hint: "region matching semantics",
            },
            FurtherReading {
                page: "commands/set",
                hint: "tracked replacement",
            },
            FurtherReading {
                page: "commands/delete",
                hint: "tracked deletion",
            },
            FurtherReading {
                page: "commands/insert",
                hint: "tracked insertion",
            },
            FurtherReading {
                page: "commands/undo",
                hint: "replay undo and snapshot undo",
            },
            FurtherReading {
                page: "commands/table",
                hint: "row and column commands",
            },
            FurtherReading {
                page: "concepts/insets",
                hint: "what cannot be tracked",
            },
            FurtherReading {
                page: "concepts/non-output",
                hint: "non-output inset visibility",
            },
        ],
    },
    HelpPage {
        id: "concepts/selectors",
        title: "selector syntax and reach",
        sections: &[
            HelpSection {
                heading: "Tags",
                body: r#"Selectors are CSS-like expressions used to locate nodes in the Concrete Syntax Tree (CST) and may select multiple nodes at once. They may deviate from CSS convention to better serve LyX.

Use block names from the saved LyX file as tags. For example, `header`, `body`, `preamble`, `modules`, `branch`, `deeper`, and `index` select their corresponding blocks. Use `lq schema` to look up layouts, inset types, and inline properties.

- `layout[...]` takes a document layout from `documentLayouts` or an inset layout from `insetLayouts`
- `inset[...]` takes an inset type from `insets`
- `inset[CommandInset ...]` takes a CommandInset subtype from that entry's `subtypes`
- `property[...]` matches any property node, including header properties (`property[textclass]`, `property[cite_engine]`, `property[biblio_style]`) and inline properties (`property[emph]`). Bare property keys (such as `header textclass` or `cite_engine`) also match.

Content tag for text nodes:

- `text`: prose, raw inset payload, preamble data, file `#` comments, or metadata text depending on the owner."#,
            },
            HelpSection {
                heading: "Combinators",
                body: r#"- A space selects descendants: `layout[Standard] inset[Formula]` finds a Formula inside a Standard paragraph. Because normal document layouts are flat siblings, a descendant query is usually useful for insets or text inside a layout, not for finding later paragraphs in a section.
- A tilde `~` selects matching siblings after an anchor, including nodes nested in their subtrees: `layout[Section] ~ layout[Standard]` matches all Standard layouts after a Section, running to the end of the document.
- A comma `,` selects the union of multiple selector arms: `layout[Section], inset[Foot]` matches all Section and Foot layouts."#,
            },
            HelpSection {
                heading: "Pseudo-class evaluation",
                body: r#"Pseudo-classes are node predicates and must follow a tag. Each is a true/false filter that keeps only nodes matching its condition. Chain several pseudo-classes to narrow selection further.

Pseudo-classes fall into two kinds.

- `:contains()`, `:not()`, `:change()`, `:property()`, and `:note()` match each node independently, so their order in a chain does not matter.
- Positional filters `:first`, `:last`, `:nth-match()`, `:adjacent()`, and `:until()` filter the matched sequence and apply in the order written, so chaining order matters.

Pass one node selector to `:not()`, `:adjacent()`, or `:until()`, and put positional filters on the outer selector (for example, `layout:not(inset[Formula]):first`). All filters are validated before matching."#,
            },
            HelpSection {
                heading: "Content and visibility filters",
                body: r#"`:contains(text)`

`:contains()` searches descendant text case-sensitively, including inset metadata. A phrase can appear in the accepted text or in the original text with pending changes rejected. Each paragraph and nested inset is searched separately. Use an explicit note or branch selector to include content hidden from PDF.

Example: `layout[Standard]:contains(some phrase)` selects the Standard paragraphs whose text contains the phrase.

`text:contains(...)` never matches: text nodes are not returned for `:contains` (lq would otherwise mutate each matched text node twice), so that selector form always yields an empty match. lq rejects any selector containing this dead arm as an invalid selector.

The text may be given bare, or quoted with either single (`'...'`) or double (`"..."`) quotes. The quotes are stripped by the parser and exist only to allow a literal `'`, `"`, `(`, or `)` inside the phrase. Prefer double quotes when the phrase itself contains an apostrophe.

`:not(selector)`

`:not()` excludes a block whose subtree contains a match of the inner selector. A `:contains()` inner also matches the block's own text, so `:contains(x)` and `:not(:contains(x))` partition the document.

Example: `layout[Standard]:not(inset[Formula])` selects the Standard paragraphs that do not contain a Formula inset.

Text and property nodes have no descendants, so they always pass.

`:note([Note|Comment])`

`:note()` matches nodes inside a private note (`Note Note` / `Note Comment`) or the note inset itself. Bare `:note` = any private note; `:note(Note)` / `:note(Comment)` = a specific type.

Example: `text:note` selects the text nodes inside a private note, and `layout:note:contains(some phrase)` selects the note-scoped layouts whose text contains the phrase.

A `:note` part makes its `,` group note-scoped, so `text, text:note` selects both visible and note text. To use `set --find` or `split-after` on a note's paragraph, select the note or its layout directly (e.g. `inset[Note Note] layout[Plain Layout]`)."#,
            },
            HelpSection {
                heading: "Tracked-state and style filters",
                body: r#"`:change(region)`

`:change(current|inserted|deleted)` filters nodes by tracked-change region: text nodes match their own region, and layouts and insets match when they sit in the parent's region or contain text in the requested region, including prose inside nested layouts of an atomically tracked inset.
Both `:change()` and `:property()` can select prose inside a private note or an inactive branch.
Property nodes and inset metadata do not match.

Example: `layout:change(deleted), inset:change(deleted)` selects the layouts and insets that sit in the deleted region or contain deleted text.

`:change()` also scopes `set --find` and `split-after`, so a phrase present in multiple regions can be disambiguated. Example: `set "text:change(current)" "new phrase" --find "old phrase"` replaces `old phrase` only in current text; `insert "layout:change(deleted)" split-after "some phrase" --text "!"` splits a paragraph inside its deleted region.

`:property(key[=value])`

`:property(key[=value])` filters nodes under an inline style state: text nodes match by their own style, and layouts and insets match when they sit in the parent's style span or contain styled text, including prose inside nested layouts.
Without `=value`, any non-default value for the key matches; with `=value`, the comparison is case-insensitive and exact.
Change markers and inset metadata do not match.

Example: `text:property(emph)` filters the text that is currently emphasized.
`:property()` also scopes `set --find` and `split-after`, so a phrase in a specific style span can be targeted."#,
            },
            HelpSection {
                heading: "Positional and range filters",
                body: r#"`:first` and `:last`

These filter the matches in query traversal order.

Example: `layout[Section]:first` selects the first Section heading, and `layout[Standard]:last` selects the last Standard paragraph.

`:nth-match(an+b)`

This filters the matches in query traversal order. Use CSS-style formulas such as `:nth-match(2)`, `:nth-match(odd)`, `:nth-match(even)`, or `:nth-match(2n+1)`. An invalid formula is rejected as an invalid selector (it would match nothing).

Example: `layout[Section]:nth-match(2)` selects the second Section heading — the second match.

`:adjacent(selector)`

`:adjacent()` matches a node whose immediately preceding meaningful sibling matches the inner selector.

Example: `layout[Standard]:adjacent(layout[Quote])` selects the Standard paragraphs that directly follow a Quote layout.

Text and property nodes between the siblings are skipped: the CST interleaves blank-line text nodes between sibling layouts, so adjacency is judged between blocks, not literal child positions.

`:until(selector)`

`:until()` bounds a `~` sibling range. It rejects a candidate when any node matching the inner selector appears in document order between the anchor and the candidate, inclusive. So the range stops before the next matching node, and that boundary node, its subtree, and everything after it are excluded.

Example: `layout[Section]:contains(some phrase):first ~ layout[Standard]:until(layout[Section])` selects the Standard paragraphs between the first section that contains `some phrase` and the next section, stopping before the next section's heading.

The check also covers descendant candidates: a bare arm such as `layout[Section]:contains(some phrase):first ~ layout:until(layout[Section])` stops the whole subtree before the next heading, so the next section's heading and its content are not pulled in.

With several anchors (the left side matched more than one node), each candidate is bounded by its nearest preceding anchor: the range from one anchor is never cut by a boundary that belongs to a later anchor's range. With a bare left arm such as `layout ~ layout:until(layout[Section])` every matched node is itself an anchor, so each boundary reopens the range after itself — anchor at one level with `:first` or a unique `:contains()` to keep the span predictable.

`:until()` without `~` is rejected as an invalid selector on every command: the bound has nothing to bound."#,
            },
            HelpSection {
                heading: "Selector scope for mutations",
                body: r#"The selector has two roles:

1. it chooses the nodes to operate on; and
2. its `:change()`, `:property()`, and `:note()` predicates define which text the search sees — the text scope for `set --find` and `split-after`.

Scope composition follows the selector:

- comma-separated arms form a union;
- chained predicates form an intersection;
- each arm searches accepted text by default and requires `:change(deleted)` to search rejected text;
- a `:note` part widens its arm to private-note prose.

Examples: `text:change(current), text:change(deleted)` includes current and deleted text but excludes inserted text; `text:change(current):property(emph)` requires both the current region and active emphasis."#,
            },
            HelpSection {
                heading: "Section scope and nested edits",
                body: r#"A bounded section selector such as `layout[Section]:first ~ <arm>:until(layout[Section])` behaves differently from standard CSS in three ways:

- `~` visits later siblings and their nested subtrees, not only direct siblings;
- `:until(layout[Section])` stops in document order before the next section heading and its subtree;
- `layout[Standard]:not(inset[Foot])` drops any `Standard` paragraph whose subtree contains a footnote, rather than filtering out the footnote inside it.

Commands also distinguish matched blocks from their contents. On a section containing body paragraphs, a footnote (`Plain Layout`), and a table cell (`Plain Layout`):

- `read --count` counts matched blocks (`layout[Standard]` selects the outer paragraphs; `layout` also selects the nested `Plain Layout` blocks).
- `find --scope` searches nested prose inside the selected blocks, including footnotes and table cells.
- `set --find` can reach a bare table cell through its enclosing `Standard` paragraph, while skipping a collapsible footnote unless `inset[Foot]` or its `Plain Layout` is selected.
- Replay undo (`lq undo <file> <selector>`) rejects only the configured author's direct changes on the selected blocks. Selecting `layout[Standard]` leaves tracked changes inside a nested table cell's `Plain Layout` untouched; selecting `layout` or the cell's `Plain Layout` reaches them. Snapshot undo (`lq undo <file>`) restores the previous snapshot as one unit.

After replay undo, run `lq outline <file> change --scope <selector>` to inspect any remaining entries. Check each entry's `author` ID and whether multiple marks share one `at` selector (such as the insertion and deletion of one cell replacement), then pass that `at` selector to `lq undo <file> <at>`."#,
            },
        ],
        further_reading: &[
            FurtherReading {
                page: "model/cst",
                hint: "node types and scale",
            },
            FurtherReading {
                page: "concepts/mutations",
                hint: "every-match mutation rules",
            },
            FurtherReading {
                page: "concepts/non-output",
                hint: "non-output insets hidden from PDF",
            },
            FurtherReading {
                page: "commands/read",
                hint: "selector inspection",
            },
            FurtherReading {
                page: "commands/schema",
                hint: "valid tag argument values",
            },
            FurtherReading {
                page: "concepts/tracked-changes",
                hint: "region matching",
            },
        ],
    },
    HelpPage {
        id: "commands/init",
        title: "initialize or view configuration",
        sections: &[
            HelpSection {
                heading: "Purpose",
                body: "lq init - Initialize or view local or global configuration.",
            },
            HelpSection {
                heading: "Usage",
                body: r#"  lq init [--global]             Read or create `.lq/config.json` if missing.
  lq init [options] [--global]   Create or update the selected config with the given options."#,
            },
            HelpSection {
                heading: "Options",
                body: r#"  --layouts-dir <path>      User-tier layouts overlay (searched before
                            the LyX user-dir and the install layouts).
                            Default: omitted.
  --refresh <mode>          Configure automatic refresh after mutations.
                            `none` (default): no refresh; LyX detects changes via polling.
                            `reload`:         write the file, then ask LyX to reload it.
                                              Warn if the request cannot be sent or LyXServer
                                              returns an error or no reply.
                            `save-reload`:    ask LyX to save first, then write and reload.
                                              Stop if the switch cannot be confirmed, the
                                              save cannot be sent, or LyX reports an error.
                                              Warn and proceed if only the save reply is missing.
                            In both reload modes, LyX can ask before discarding unsaved edits.
  --track-changes <on|off>  Enable or disable tracked changes for mutation commands.
                            Default: `on`.
  --source-lines <on|off>   Include one-based `line` values in applicable
                            command results and Preview selections. Default: `off`.
  --author-name <name>      Name for tracked edits and replay undo.
                            Use one line; the name itself must not contain double
                            quotes (quote the shell argument when it contains spaces).
                            Choose a distinct name. See `lq help tracked-changes`.
                            Default: "lq user".
  --max-cache-entries <n>   Cap on cached Preview images (`cache/raster/*.png`).
                            0 disables the cache. Must be a complete
                            non-negative integer. Default: 50."#,
            },
            HelpSection {
                heading: "State scope",
                body: r#"Commands use the nearest ancestor containing `.lq` as local state, or the global
`~/.lq` when there is none (`lq help state-scope`). `--global` changes only the
init target; all other options apply to either scope."#,
            },
            HelpSection {
                heading: "Config precedence",
                body: r#"New config: built-in defaults, then explicit options. `layoutsDir` is only
written when `--layouts-dir` is passed.
Existing config: existing values, then explicit options; omitted values
persist, including a previously stored `layoutsDir` (user-tier overlay)."#,
            },
            HelpSection {
                heading: "Layout search order",
                body: r#"Layout search: optional overlay → LyX user-dir →
install layouts → document LocalLayout. Init JSON reports `layoutSearch`
(order) and `layoutRoots` (resolved paths)."#,
            },
            HelpSection {
                heading: "Refresh reachability probe",
                body: r#"Setting a non-`none` refresh mode runs a fast reachability probe; a probe
warning reports if LyXServer is currently unreachable but does not abort init."#,
            },
        ],
        further_reading: &[FurtherReading {
            page: "concepts/state-scope",
            hint: "state selection and artifacts",
        }],
    },
    HelpPage {
        id: "commands/schema",
        title: "valid layouts and properties for a document class",
        sections: &[
            HelpSection {
                heading: "Purpose",
                body: "lq schema - Return the semantically valid layouts and properties for a document's class.",
            },
            HelpSection {
                heading: "Usage",
                body: "  lq schema <file>",
            },
            HelpSection {
                heading: "Arguments",
                body: "  <file>      The path to the .lyx file.",
            },
            HelpSection {
                heading: "Output",
                body: r#"The response's `data` contains six fields:
  `textclass`          The document's text class name (e.g. `article`, `book`).
  `documentLayouts`    Styles valid for this document class (e.g. `Section`, `Standard`).
  `insetLayouts`       Layouts valid inside insets (e.g. `Plain Layout`).
  `insets`             Valid insets. Use `kind` to choose the file shape when writing:
                       `collapsible`  status line, then nested layouts
                       `command`      CommandInset params (one per line)
                       `content`      type-specific payload after the header
                       `tabular`      Tabular metadata block
                       `spacing`      short spacing inset
                       `formatting`   short inline inset
                       `misc`         remaining specialized shapes
  `inlineProperties`   Valid inline property keys (e.g. `family`, `lang`).
  `headingHierarchy`   Heading layouts with their TocLevel values.

The document's `textclass` selects the matching `.layout` file from the configured
layouts directory, or from the highest installed LyX version auto-detected at runtime.
If that `.layout` file cannot be read, `schema` emits a warning and returns a fallback
schema with the built-in insets and inline properties."#,
            },
        ],
        further_reading: &[FurtherReading {
            page: "model/cst",
            hint: "valid values for each node tag",
        }],
    },
    HelpPage {
        id: "commands/dump",
        title: "output the document structure",
        sections: &[
            HelpSection {
                heading: "Purpose",
                body: "lq dump - Output the document structure.",
            },
            HelpSection {
                heading: "Usage",
                body: "  lq dump <file> [<selector>] [options]",
            },
            HelpSection {
                heading: "Arguments",
                body: r#"  <file>      The path to the `.lyx` file.
  <selector>  A CSS-like selector.
              Omit the selector to dump the full CST, including hidden insets.
              With a selector, dump matched nodes with tracked changes annotated.
              Hidden prose follows the non-output rule (`lq help non-output`);
              structural selectors return matched nodes in selector-arm order
              (document order within each comma-separated arm)."#,
            },
            HelpSection {
                heading: "Options",
                body: r#"  --depth <n>  Limit parse-tree nesting. Use 0 for the root node,
               1 for its direct children, or omit the flag for full depth."#,
            },
            HelpSection {
                heading: "Saved source lines",
                body: r#"With `sourceLines` enabled, each selector-scoped wrapper carries the matched node's `line` in `data.line` or `data[].line`. This includes `--depth 0`. A full-document dump omits source lines."#,
            },
            HelpSection {
                heading: "Large output",
                body: r#"Output is several times larger than the .lyx file, and large output is
truncated by the terminal. Check the file size first and zoom in with a
narrower selector or `--depth` for large documents."#,
            },
        ],
        further_reading: &[
            FurtherReading {
                page: "model/cst",
                hint: "CST structure",
            },
            FurtherReading {
                page: "concepts/non-output",
                hint: "non-output insets in the CST",
            },
            FurtherReading {
                page: "commands/outline",
                hint: "table of contents and tables",
            },
        ],
    },
    HelpPage {
        id: "commands/outline",
        title: "list outline entries and audit references",
        sections: &[
            HelpSection {
                heading: "Purpose",
                body: "lq outline - List outline entries and audit references.",
            },
            HelpSection {
                heading: "Usage",
                body: r#"  lq outline <file> [<list>] [options]

The default list is `tableofcontents`. It shows headings, short titles,
numbers, and labels. Use `table`, `figure`, or `equation` to find tables,
graphics, and displayed equations. Built-in lists also include `citation`,
`footnote`, `note`, `child`, `listing`, `marginalnote`, `nomencl`, `index`,
`math-macro`, and `external`. Use `--lists` to discover the non-empty lists
available in the document."#,
            },
            HelpSection {
                heading: "Arguments",
                body: r#"  <file>      The path to the `.lyx` file.
  <list>      Outline list name."#,
            },
            HelpSection {
                heading: "Options",
                body: r#"  --lists             List the non-empty lists as `{lists:[{key,name,count}]}`.
                      Use alone or with `--scope`.
  --nth <n>           Match an entry by its one-based outline position in the saved file.
  --number <value>    Match a non-empty displayed number exactly, for example `A.1`.
                      Use `--nth` for unnumbered entries.
  --depth <level>     Limit `tableofcontents` by LyX TocLevel (Part=-1, Chapter=0,
                      Section=1). Applies only to `tableofcontents`. Use a signed integer.
  --filter <text>     Match displayed text and numbers, ignoring case.
  --scope <selector>  Limit the result to selected nodes and their contents."#,
            },
            HelpSection {
                heading: "Selecting entries",
                body: r#"Entries inside non-output insets (private notes and inactive branches)
keep their saved-file positions and are omitted unless `--scope` selects
them. For example, `--scope 'inset[Branch draft]'` includes the inactive
`draft` branch. The `note` list shows private notes directly, and the
`branch` list shows each branch's active or inactive state.

Pass `at`, `float_at`, or `graphics_at` to `lq read <file> <selector>`. Pass
`grid_at` to `lq table <file> <selector>` to read a grid. Matching a float
includes its children in scope. Unnumbered entries have an empty `number`.
An unresolved number is `null` and includes a `number_reason`."#,
            },
            HelpSection {
                heading: "Saved source lines",
                body: r#"With `sourceLines` enabled, `line` locates each result in its saved file. A Formula entry uses its opening line, and each child equation row uses its first TeX line. References and definitions written in Formula or ERT use the line where the command starts. `--lists` reports list names and counts."#,
            },
            HelpSection {
                heading: "Changes",
                body: r#"Use `lq outline <file> change` to review text, row, and column changes in
saved order. Each entry includes `kind` (`inserted`|`deleted`), `author`
(numeric ID), `author_name` (`null` if the document has no clear name for that ID),
`ts`, `at`, `snippet`, and `paragraph_break`, plus numeric `row` or `column`
for table structure changes. Different IDs can share a name, and several
changes can share one `at`. Use `--scope` to inspect remaining changes in a
section; see `lq help selectors`.

`paragraph_break: true` means the change includes the paragraph break (¶).
The `snippet` omits the mark and can be empty. See `lq help undo` for what
rejecting a break does."#,
            },
            HelpSection {
                heading: "Checking references",
                body: r#"Use `lq outline <file> label` to read label targets, their numbers and
captions, and the sentences that refer to them. Use `brokenrefs` to
find missing or unverified references and citation keys. Open each
occurrence with its `at` selector.

Lookups include readable child documents. Resolve each reported `file` path
relative to the directory of the audited document, then pass that path
and its `at` selector to `lq read`. `--scope` limits the occurrences shown,
while `use_count` and `unused` describe the whole named file. Check
`coverage` and `source` for unverified results. References naming an
`external_file` point outside this document: they remain unverified and do
not count as uses of a local label."#,
            },
        ],
        further_reading: &[
            FurtherReading {
                page: "commands/table",
                hint: "read or edit a table grid",
            },
            FurtherReading {
                page: "concepts/non-output",
                hint: "non-output note and branch scope",
            },
            FurtherReading {
                page: "concepts/selectors",
                hint: "section scope and --scope traversal",
            },
        ],
    },
    HelpPage {
        id: "commands/preview",
        title: "render a preview of the saved document",
        sections: &[
            HelpSection {
                heading: "Purpose",
                body: "lq preview - Render a preview of the saved document.",
            },
            HelpSection {
                heading: "Usage",
                body: "  lq preview <file>",
            },
            HelpSection {
                heading: "Arguments",
                body: r#"  <file>      The path to the saved .lyx file. The command reads disk
              contents only; it does not accept unsaved editor text."#,
            },
            HelpSection {
                heading: "Output",
                body: r#"One JSON object on stdout:
  `contract`      Always `lyx-preview/live-1`.
  `projection`    Always `live`.
  `html`          Escaped reader-facing HTML.
  `source`        Saved-source identity: absolute path, SHA-256 of raw file
                  bytes (`hashAlgorithm` `sha256`, `hashInput` `raw-file-bytes`),
                  `diskHash`, `lineEnding` (`lf`|`crlf`|`mixed`), `lineCount`, and
                  `fresh=true` (this command always reads the saved file).
  `capabilities`  `mapping` and `outline` are true; `review`, `editing`, and
                  `sourceReveal` are false. All five fields are present as
                  booleans.
  `diagnostics`   Structured notes such as unknown insets.
  `changes`       Ordered tracked-change regions in document order: each
                  entry carries `ordinal`, `type` (`inserted`|`deleted`), resolved
                  `author`, raw timestamp `ts`, `anchorId` (`change-N` on the
                  `<ins>`/`<del>` wrapper; copied to `changeId` in `lqsel.json`),
                  and a collapsed text `snippet`. `paragraph_break` is true when
                  the change includes a paragraph break. The snippet omits the ¶ mark.
  `tokens`        Read-first mapping tokens: each has `id` (equals the HTML
                  `id`/`data-ref`) and `bundle` `{selector, optional
                  file+diskHash+via when the owner is an included
                  child .lyx}`. The selector is a read reference for `bundle.file`
                  when set, else for `source.path` — not a mutation selector.
  `outline`       Heading tree for the reader outline (`level`, `number`, `text`, `id`).
  `navigate`      Navigation lists: `figures`, `tables`, `equations`, `labels`,
                  `listings`, and `algorithms`.
  `warnings`      Non-fatal messages from the CLI envelope. May include UTF-8
                  notes for include/listing children, schema layouts, bind maps,
                  and bib files; incomplete-file recovery (Preview shows what it can);
                  and a missing or unknown document class (preview uses `article`).
                  The document still renders and the command still succeeds.

With `sourceLines` enabled, `bundle.line` locates the owner in its saved file,
and `bundle.via.line` locates the Include in the immediate parent file.
LyX Preview copies these fields to `line` and `via.line` in `lqsel.json`.

A parse or file error is the usual `{code, message}` JSON object and a
non-zero exit. A file LyX would refuse (no `\end_document`, or not a readable
LyX document) is `PARSE_ERROR`. Missing layout search paths is `LAYOUT_NOT_FOUND`.
The command does not mutate the file."#,
            },
            HelpSection {
                heading: "Constraints",
                body: r#"- Tracked changes are all rendered in place: insertions as
  `<ins class="change-inserted" id="change-N">` and deletions as
  `<del class="change-deleted" id="change-N">`, with the `changes[]` index
  describing each region. The reader chooses between `original` (before changes),
  `tracked` (edits with markup), and `clean` (changes accepted) display modes.
- Changes lists saved paragraph breaks with ¶. `tracked` mode draws ¶
  between paragraphs in the same body or inset. `clean` and `original`
  hide the mark.
- Page references use LyX work-area labels. Hover for the target key
  and check the typeset document for the page number. `BROKEN` means
  the label is missing. For `UNVERIFIED`, finish saving the file and
  run `lq outline <file> brokenrefs` on the master document.
- ERT appears as an escaped `ERT` chip; Note/Comment appear as click-disclosable
  private notes; Greyedout is a collapsed chip. These appear in Preview only (native
  XHTML omits them).
- Preview hides inactive branches and skips non-output insets when collecting
  headings and navigation entries.
- Formulas use a TeX→MathML subset with escaped fallback; they are not executed.
- Unknown insets become an escaped, marked fallback plus a diagnostic.
- Mapping tokens are emitted on supported owners (HTML `id`/`data-ref`).
  There is no source reveal and no send-to-chat command."#,
            },
        ],
        further_reading: &[
            FurtherReading {
                page: "commands/init",
                hint: "layoutSearch / layoutRoots and --layouts-dir overlay",
            },
            FurtherReading {
                page: "model/cst",
                hint: "the tree this projection is built from",
            },
            FurtherReading {
                page: "concepts/non-output",
                hint: "non-output insets in Preview",
            },
            FurtherReading {
                page: "concepts/tracked-changes",
                hint: "change wrappers plus the ordered changes index",
            },
        ],
    },
    HelpPage {
        id: "commands/read",
        title: "output matching nodes and text content",
        sections: &[
            HelpSection {
                heading: "Purpose",
                body: "lq read - Output matching nodes and text content.",
            },
            HelpSection {
                heading: "Usage",
                body: r#"  lq read <file> <selector> [options]

Each result carries a count and tracked-change annotations. Hidden prose
follows the non-output rule (`lq help non-output`): a bare `text` selector
skips it, an explicit note or branch path reads it, and structural selectors
include hidden insets in saved-file order."#,
            },
            HelpSection {
                heading: "Arguments",
                body: r#"  <file>      The path to the .lyx file.
  <selector>  A CSS-like selector.
              A selector with no matches is an empty result, not an error."#,
            },
            HelpSection {
                heading: "Options",
                body: r#"  --count     Return match counts grouped by node label (`tag[args]`).
              For text nodes, this counts individual text runs, not paragraphs.
  --text-only Output the text content of each matched node with structural
              annotations, separated by a double newline. Matched block nodes
              get a `tag[args]` prefix. Adjacent paragraphs inside a match
              are separated by a newline. Nested collapsible insets (such as
              footnotes, notes, and floats) show a marker such as `inset[Foot]`;
              other insets can show a value such as
              `inset[CommandInset ref] (sec:intro)`. Select `inset[ERT]`
              directly to read its LaTeX, with one line per paragraph and
              backslashes restored. Tracked text keeps its
              `\change_deleted{...}` and `\change_inserted{...}` markers."#,
            },
            HelpSection {
                heading: "Saved source lines",
                body: r#"With `sourceLines` enabled, each matched root in `data` carries its saved `line`. `--text-only` includes a top-level `line` for a single match, including when combined with `--count`. A count-only result omits `line`."#,
            },
            HelpSection {
                heading: "Large output",
                body: r#"Output is several times larger than the `.lyx` file and may be truncated by the
terminal. See `lq help dump` for the general limit; here, narrow the selector
or use `--count`."#,
            },
        ],
        further_reading: &[
            FurtherReading {
                page: "model/cst",
                hint: "CST node types and scale",
            },
            FurtherReading {
                page: "concepts/selectors",
                hint: "selector syntax",
            },
            FurtherReading {
                page: "concepts/non-output",
                hint: "non-output inset visibility",
            },
            FurtherReading {
                page: "concepts/insets",
                hint: "collapsible vs inline inset previews",
            },
        ],
    },
    HelpPage {
        id: "commands/find",
        title: "search accepted prose and return paragraph selectors",
        sections: &[
            HelpSection {
                heading: "Purpose",
                body: "lq find - Search accepted prose and return paragraph selectors.",
            },
            HelpSection {
                heading: "Usage",
                body: r#"  lq find <file> <pattern> [options]

Search for a literal phrase in accepted text (`current` + `inserted`).
For example, `lq find paper.lyx 'Column (3)'` searches for the parentheses as typed.
Use `--regex` for a pattern such as `columns?\s*\([0-9]+\)`. Use `--` before a
pattern such as `---` or `--help`."#,
            },
            HelpSection {
                heading: "Arguments",
                body: r#"  <file>      The path to the `.lyx` file.
  <pattern>   Literal phrase or regular expression to search for."#,
            },
            HelpSection {
                heading: "Options",
                body: r#"  --regex             Interpret `<pattern>` as a regular expression.
  --ignore-case       Match without regard to case.
  --word              Use LyX whole-word boundaries, including apostrophes and hyphens.
  --count             Count matching paragraphs once each.
  --scope <selector>  Search matching layouts and ERT insets or their descendants.
                      See `lq help selectors` for how section selectors compare across
                      `find`, `set`, and `undo`."#,
            },
            HelpSection {
                heading: "Search text",
                body: r#"Search includes headings, table cells, captions, footnotes, and decoded ERT.
Non-output insets (private notes and inactive branches) are omitted by default.
`--scope` limits where `find` searches; rejected (`deleted`) text is never
searched, even when the scope selector names `:change(deleted)`.
Each match fits within one paragraph or ERT inset and stays on one side
of any inset other than character insets such as quotes and spaces.
Formulas, reference keys, table markup, and generated inset labels are excluded.
Empty patterns are errors. Empty regular expression matches are skipped."#,
            },
            HelpSection {
                heading: "Results and edits",
                body: r#"`paragraphs` contains an `at` selector, `text`, and `matches` for each result
in document order. Each match has zero-based character offsets into `text`,
with `end` exclusive. A search with no hits succeeds with an empty
`paragraphs` array, or `count: 0` with `--count`.

With `sourceLines` enabled, `paragraphs[].line` locates the layout or ERT opening,
and `matches[].line` locates the start of each match in the saved file.

Pass `at` to `lq read` to reopen that paragraph or ERT inset in the same saved
revision. To edit prose, use that selector and choose a unique literal phrase in
the paragraph. `set --find` and `insert split-after` search again for the
case-sensitive substring. `set --find` replaces every literal occurrence
in its edit scope, including an occurrence inside a longer word."#,
            },
        ],
        further_reading: &[
            FurtherReading {
                page: "concepts/non-output",
                hint: "scope non-output insets",
            },
            FurtherReading {
                page: "concepts/selectors",
                hint: "section scope and nested edits",
            },
            FurtherReading {
                page: "concepts/insets",
                hint: "collapsible inset boundaries",
            },
            FurtherReading {
                page: "commands/read",
                hint: "open a search result by selector",
            },
            FurtherReading {
                page: "commands/set",
                hint: "replace a literal phrase in the selected paragraph",
            },
        ],
    },
    HelpPage {
        id: "commands/bib",
        title: "extract references from the bibliography",
        sections: &[
            HelpSection {
                heading: "Purpose",
                body: "lq bib - Extract references with key, author, title, and year from the bibliography.",
            },
            HelpSection {
                heading: "Usage",
                body: "  lq bib <file> [options]",
            },
            HelpSection {
                heading: "Arguments",
                body: "  <file>      The path to a `.lyx` document with linked `.bib` files or the path to a `.bib` file.",
            },
            HelpSection {
                heading: "Options",
                body: r#"  --search <text>
              Filter references by a case-insensitive substring match across
              key, author, title, and year. When multiple words are provided, all must match.
              Omit for all references."#,
            },
        ],
        further_reading: &[FurtherReading {
            page: "commands/insert",
            hint: "insert a citation with --cite",
        }],
    },
    HelpPage {
        id: "commands/table",
        title: "read and edit a table grid",
        sections: &[
            HelpSection {
                heading: "Purpose",
                body: "lq table - Read or edit one LyX table grid (a Tabular inset, standalone or inside a table float). Find grids with `lq outline <file> table`.",
            },
            HelpSection {
                heading: "Usage",
                body: r#"  lq table <file> [<picker>] [--scope <selector>] [<operation>]
  lq table <file> [<picker>] set (--data <json> | --data-file <path>)
  lq table <file> [<picker>] add-row [--index <n>] [--data <json> | --data-file <path>]
  lq table <file> [<picker>] add-column [--index <n>] [--data <json> | --data-file <path>]
  lq table <file> [<picker>] delete-row --index <n>
  lq table <file> [<picker>] delete-column --index <n>

Omit `<operation>` to read. Omit `<picker>` when there is exactly one grid in scope."#,
            },
            TRACKED_AUTHOR,
            HelpSection {
                heading: "Arguments",
                body: r#"  <file>             The path to the `.lyx` file.
  <picker>           Choose one `grid_at` selector, `--nth <n>` (one-based outline position),
                     or `--number <value>` (displayed number). A float with one eligible grid
                     opens that grid."#,
            },
            HelpSection {
                heading: "Options",
                body: r#"  --scope <selector> Limit selection to the same scope as `lq outline <file> table`.
  --data <json>      For `set`, supply a rectangular JSON grid matching the saved
                     dimensions or a sparse patch such as `{"2,1":"Total"}`.
                     For `add-row` or `add-column`, supply one JSON array of cells.
                     Omit data to add a blank row or column.
  --data-file <path> Read the same JSON from a UTF-8 file. Use `-` for stdin.
  --index <n>        One-based row or column. Add at the end by default. Keep at
                     least one row and one column."#,
            },
            HelpSection {
                heading: "Output",
                body: r#"The result has the grid's `nth`, `number`, `grid_at`, `kind`, `region`, `rows`,
`columns`, and `data`, plus owner fields (`float_at`, `caption`, `label`/`labels`,
`number_reason`) when present and `insets_with_status` for collapsible insets
such as footnotes (`lq help insets`).

Cells are strings or arrays of prose and inline insets such as
`["Estimate ", {"formula":"$0.42$"}]`. A single inset object also works as input.
Supported inline inset objects:
  `{"formula":"$x$"}`                                  same math delimiters as `insert --formula`
  `{"ref":"eq:effect","cmd":"eqref"}`                  `cmd` defaults to `ref`
  `{"citation":"Key1,Key2","cmd":"citep","before":"see","after":"p. 4"}`
                                                       `cmd` defaults to `citet`; notes optional
  `{"label":"tab:results"}`                            label key
  `{"graphics":"fig.png"}`                             editing an existing image keeps size and crop
  `{"superscript":"2"}` / `{"subscript":"i"}`          plain script text
Use `\n` in prose for a new paragraph where LyX supports it.

Pass `data` back to `set` to round-trip the grid. A write preserves untouched
cells and the LyX parameters of retained insets. Keep each inset's `at`
selector when passing `data` back through a pass-through inset, and whenever
equal inset values must be distinguished.

`data` uses physical cell coordinates, including pending-deleted rows and
columns. Use the top-left cell to edit a merge and keep the other positions
empty. Pending changes are reported in `row_changes`, `column_changes`, and
`cell_changes` when present.

With `save-reload` enabled, `set` checks the saved grid before refreshing.
Save grid creation or dimension changes in LyX before running `set`."#,
            },
            HelpSection {
                heading: "Saved source lines",
                body: r#"With `sourceLines` enabled, the top-level `line` locates the grid in the saved file. A read adds a `line` to each inset in `insets_with_status`. A write reports the grid's location after saving. For an ambiguous selection, `candidates[].line` locates each candidate grid or float."#,
            },
        ],
        further_reading: &[
            FurtherReading {
                page: "commands/insert",
                hint: "create with --table",
            },
            FurtherReading {
                page: "commands/set",
                hint: "one cell",
            },
            FurtherReading {
                page: "concepts/tracked-changes",
                hint: "grid replay vs cell replay",
            },
            FurtherReading {
                page: "concepts/selectors",
                hint: "use grid_at to open the grid",
            },
            FurtherReading {
                page: "concepts/insets",
                hint: "collapsible vs inline insets",
            },
        ],
    },
    HelpPage {
        id: "commands/set",
        title: "overwrite targeted nodes with new text",
        sections: &[
            HelpSection {
                heading: "Purpose",
                body: "lq set - Overwrite the targeted nodes with new text content.",
            },
            HelpSection {
                heading: "Usage",
                body: r#"  lq set <file> <selector> <new text>                     Replace a layout's direct text, a text
                                                          node's whole text, or a property value.
                                                          Insets in a layout are preserved.
  lq set <file> <selector> <new text> --find <substring>  Replace all case-sensitive occurrences of
                                                          <substring> in the matched nodes' accepted text.
                                                          Can match across text-node boundaries (e.g.
                                                          tracked change or style) within one paragraph.
                                                          Skips nested collapsible insets (such as
                                                          footnotes, notes, and floats). Add
                                                          :change(deleted) to edit rejected text.
  lq set <file> <selector> <new text> --replace-all       Replace ALL children of the target block,
                                                          including its insets."#,
            },
            TRACKED_AUTHOR,
            HelpSection {
                heading: "Arguments",
                body: r#"  <file>      The path to the .lyx file.
  <selector>  A CSS-like selector.
  <new text>  The new text content to apply to the matched nodes."#,
            },
            HelpSection {
                heading: "Safety",
                body: r#"If a selector matches both a layout and its direct text or change
markers, plain `set` replaces the paragraph once; separately selected
paragraphs inside insets still receive their own replacements.

When a layout rewrite covers the text on both sides of an inset, `set`
moves it to the end of the paragraph and reports a warning.

A default `set` on an inset is rejected because it would destroy the inset's
structure (e.g. wiping `LatexCommand` and `name` lines).
With tracking on, editing inset metadata is rejected (`lq help tracked-changes`).

With `--find`, `changes` lists only targets that had a match, once each in selector order."#,
            },
            HelpSection {
                heading: "Saved source lines",
                body: r#"With `sourceLines` enabled, `changes[].line` locates the selected node after the save. If a tracked rewrite replaces that node, its entry omits `line`. Use `lq outline <file> change` to locate the saved change markers."#,
            },
        ],
        further_reading: &[
            FurtherReading {
                page: "concepts/tracked-changes",
                hint: "tracked replacement",
            },
            FurtherReading {
                page: "concepts/selectors",
                hint: "section scope, --find reach, and nested edits",
            },
            FurtherReading {
                page: "concepts/insets",
                hint: "collapsible inset boundaries",
            },
            FurtherReading {
                page: "concepts/mutations",
                hint: "every-match mutation rules",
            },
        ],
    },
    HelpPage {
        id: "commands/delete",
        title: "delete targeted nodes",
        sections: &[
            HelpSection {
                heading: "Purpose",
                body: "lq delete - Delete targeted nodes as whole units.",
            },
            HelpSection {
                heading: "Usage",
                body: "  lq delete <file> <selector>",
            },
            TRACKED_AUTHOR,
            HelpSection {
                heading: "Arguments",
                body: r#"  <file>      The path to the `.lyx` file.
  <selector>  A CSS-like selector."#,
            },
            HelpSection {
                heading: "Safety",
                body: r#"With tracking on, targets already marked deleted are skipped. If all targets
are skipped, the previous undo snapshot remains available."#,
            },
            HelpSection {
                heading: "Saved source lines",
                body: r#"With `sourceLines` enabled, `changes[].line` locates a tracked-deleted node that remains in the saved file. Entries for physically removed nodes omit `line`."#,
            },
        ],
        further_reading: &[
            FurtherReading {
                page: "concepts/tracked-changes",
                hint: "tracked deletion",
            },
            FurtherReading {
                page: "concepts/mutations",
                hint: "every-match mutation rules",
            },
        ],
    },
    HelpPage {
        id: "commands/insert",
        title: "insert new blocks or properties",
        sections: &[
            HelpSection {
                heading: "Purpose",
                body: "lq insert - Insert new blocks or properties relative to a selector.",
            },
            HelpSection {
                heading: "Usage",
                body: r#"  lq insert <file> <selector> split-after <match> --text <content>
              Insert bare text inline into the target block.
              `--text` requires `--layout` except with `split-after`.
  lq insert <file> <selector> <position> --layout <name> --text <content>
              Insert a layout block with the given name and text.
              Position cannot be `split-after`.
  lq insert <file> <selector> <position> --cite <key> [--cite-cmd <cmd>]
              Insert a CommandInset citation. `--cite-cmd`: `citet`
              (default), `cite`, `citep`, `citeauthor`, `citeyear`, `citeyearpar`,
              `citebyear`, `footcite`, `autocite`, `citetitle`, `fullcite`, `footfullcite`,
              `nocite`, `keyonly`.
  lq insert <file> <selector> <position> --ref <label> [--ref-cmd <cmd>]
              Insert a CommandInset cross-reference. `--ref-cmd`:
              `ref` (default), `eqref`, `pageref`, `vpageref`, `vref`, `nameref`, `formatted`,
              `labelonly`.
  lq insert <file> <selector> <position> --label <name>
              Insert a CommandInset label with the given name.
  lq insert <file> <selector> <position> --footnote <text>
              Insert a Foot inset containing a Plain Layout with `<text>`.
  lq insert <file> <selector> <position> --formula <tex>
              Insert a Formula. Use `$...$` for inline math or `$$...$$`,
              `\[...\]`, or a matching `\begin` and `\end` for display math.
  lq insert <file> <selector> before|after (--table <json> | --table-file <path>)
              Insert a table float with an empty caption. Use a JSON grid
              such as `[["Label",{"formula":"$x$"}]]`. Use `-` as `<path>` for stdin.
  lq insert <file> <selector> <position> --raw-file <path>
              Read raw LyX syntax from a file, parse it into CST nodes, validate,
              and insert."#,
            },
            TRACKED_AUTHOR,
            HelpSection {
                heading: "Arguments",
                body: r#"  <file>      The path to the `.lyx` file.
  <selector>  A CSS-like selector.
  <position>  Where to insert relative to each matched target:
              `before` / `after`    Insert a block as a sibling of the target:
                                    a layout next to a layout, or an inline
                                    inset next to a node inside a layout.
              `prepend` / `append`  Insert a block as a child of the target block:
                                    an inset inside a layout, or a nested layout
                                    inside an inset.
              `split-after <match>` Split the target block's prose right after the
                                    exact, case-sensitive `<match>` substring and
                                    insert at that point. Targets a block node, not
                                    a direct `text` node (put `:change()` or `:property()`
                                    on the containing block). The `<match>` must appear
                                    exactly once in the matched prose; a missing
                                    or repeated match is rejected. Search follows
                                    the `set --find` rule: accepted text only,
                                    nested collapsible insets skipped, and
                                    `:change(deleted)` for rejected text
                                    (`lq help insets`, `lq help selectors`)."#,
            },
            HelpSection {
                heading: "Saved source lines",
                body: r#"With `sourceLines` enabled, `changes[].line` locates the insertion anchor in the file just saved, when that anchor survives the edit."#,
            },
        ],
        further_reading: &[
            FurtherReading {
                page: "concepts/insets",
                hint: "inset structure and helpers",
            },
            FurtherReading {
                page: "concepts/tracked-changes",
                hint: "tracked insertion",
            },
        ],
    },
    HelpPage {
        id: "commands/undo",
        title: "revert edits",
        sections: &[
            HelpSection {
                heading: "Purpose",
                body: "lq undo - Revert edits with snapshot undo or replay undo.",
            },
            HelpSection {
                heading: "Usage",
                body: r#"  lq undo <file>                         Snapshot undo (1-level, any mutation).
                                         Consumes the snapshot in the selected local
                                         or global state to revert the last (tracked
                                         or plain) mutation as one unit; restores
                                         the saved document state by path. Each file
                                         keeps its own snapshot, even when files
                                         have identical contents.

  lq undo <file> <selector> [<substring>]
                                         Replay undo (unlimited levels, author-scoped).
                                         Removes tracked-change blocks made by the
                                         current author as direct children of matched
                                         block nodes; with `<substring>`, only blocks
                                         whose text contains it. On a table grid,
                                         reverts marked rows or columns (with
                                         `<substring>`, every marked row or column
                                         whose prose contains it — or nothing if that
                                         text sits on both a row and a column; the last
                                         remaining row or column is skipped). Can be
                                         reverted by snapshot undo.

The JSON result sets `method` to `snapshot` for snapshot undo or `replay` for replay undo."#,
            },
            HelpSection {
                heading: "Snapshot compatibility",
                body: r#"Failed edits and edits that leave the file unchanged keep the previous undo
snapshot. lq can write compact snapshots that older versions cannot read
(newer versions still read older snapshots). Run `lq undo <file>` with the
version that made the edit or a newer one."#,
            },
            HelpSection {
                heading: "Arguments",
                body: r#"  <file>       The path to the `.lyx` file.
  <selector>   A CSS-like selector.
  <substring>  Text inside the `change_deleted` or `change_inserted` block to revert,
               or prose of a tracked table row or column.

Replay undo needs one saved ID matching your author name; snapshot undo does
not use an author name. When the name is ambiguous or the calculated ID is
taken, lq stops (`lq help tracked-changes`)."#,
            },
            HelpSection {
                heading: "Replay targets block nodes",
                body: r#"Replay undo targets block nodes: a selector that matches only text or property
nodes, or a block whose changes sit inside a nested inset, produces a
warning and reverts nothing. See `lq help selectors` for how a section
selector behaves across `set`, `outline change`, and replay undo.

Rejecting an inserted paragraph break joins the selected paragraph to the next one
in the document body or the same inset. The next paragraph's text and any changes
outside the replay selection are preserved. At the end of the body or inset, replay
clears the break mark.
An inserted break with no changed text can be reverted by omitting `<substring>`."#,
            },
            HelpSection {
                heading: "Saved source lines",
                body: r#"With `sourceLines` enabled, `changes[].line` locates each restored block after snapshot undo, or the block that owns each reverted change after replay undo."#,
            },
        ],
        further_reading: &[
            FurtherReading {
                page: "concepts/state-scope",
                hint: "snapshot storage",
            },
            FurtherReading {
                page: "concepts/tracked-changes",
                hint: "replay semantics",
            },
            FurtherReading {
                page: "concepts/selectors",
                hint: "section scope and replay undo",
            },
        ],
    },
];

pub fn home_page() -> &'static HelpPage {
    &HELP_PAGES[0]
}

pub fn find_page(id: &str) -> Option<&'static HelpPage> {
    HELP_PAGES.iter().find(|p| p.id == id)
}

pub fn find_by_reach(reach: &str) -> Option<&'static HelpPage> {
    HELP_PAGES.iter().find(|p| reach_of(p.id) == reach)
}

pub fn find_by_alias(alias: &str) -> Option<&'static HelpPage> {
    HELP_PAGES.iter().find(|p| alias_of(p.id) == Some(alias))
}

pub struct GroupedPages {
    pub group: PageGroup,
    pub pages: Vec<&'static HelpPage>,
}

pub fn grouped_pages() -> Vec<GroupedPages> {
    [PageGroup::Model, PageGroup::Concepts, PageGroup::Commands]
        .into_iter()
        .map(|group| GroupedPages {
            group,
            pages: HELP_PAGES
                .iter()
                .filter(|p| group_of(p.id) == Some(group))
                .collect(),
        })
        .collect()
}
