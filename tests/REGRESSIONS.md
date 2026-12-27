# Regression properties

The tables below connect historical failures to the generated inputs that now exercise those behaviors. A single property often covers a sequence of fixes. For example, the insertion tests vary the target, payload, reviewer, tracking mode and number of matches together. The tests compare saved bytes, parsed trees, independent models or public results, depending on which behavior broke.

## Running the checks

- `cargo test --locked` runs the Rust properties alongside the example tests. The Windows-only checks use private named pipes and a mock patch directory. They never connect to LyX or replace an installed executable.
- In `lyx_preview`, run `npm ci` and `npm test`. The generated host and webview interactions use mocked editor and process boundaries.
- To stress a particular property, run e.g. `PROPTEST_CASES=2000 cargo test --locked --test property_test selectors::chained_ranges`. In PowerShell set `$env:PROPTEST_CASES = '2000'` for that invocation. Keep process-spawning suites at their normal budgets unless deliberately stress testing them.
- Rust replays saved failing seeds beside the integration source or under `proptest-regressions/`. For fast-check, use the printed seed and path in the failing `fc.assert` options to reproduce the minimized case.
- For a new bug, first generalize the observed input and identify an independent expected result. Keep a fixture or saved seed where useful. Update the relevant row or add a family if the failure needs a different model.

## Reading the index

The audit starts with the initial import and runs through `4fa93c9`. It uses the product history, release notes, regression fixtures, test reports and development logs. Short IDs are search keys for `git show`, including feature commits where a fix was bundled. D refers to the original development logs through v0.7. R refers to the renumbered logs from v0.8. TR identifies a pilot report. Logs outside this repository are optional.

The links go to the executable suites. Some Rust suites share helpers with the integration test that includes them. Tests for contracts carried over from Deno exercise today's Rust implementation. The checks retain the historical intent where a command or wire format changed.

## CLI input and saved state

| Previously failing behavior and current rule | Properties | History |
| --- | --- | --- |
| Flag values that resemble options remain literal. Unknown options, missing values and extra operands produce one error before an edit, without success warnings. | [flags][s-flags], [edits][s-edits] | D48, D87–88, D120, TR61, R023–026<br>`5b17a61` `d1722fd` `a49a8fd` `4c738ca` `680fd25` `33fbe66` `f4a74da` `15d7c9f` `1f012a0` `c715c29` |
| Reject invalid suffixes and retired commands before file creation or template lookup. Mixed-case LyX files retain their original path. | [flags][s-flags] | D6, D70–71, D120<br>`d116060` `041d736` `c7b9e36` `c945f0d` `d1722fd` |
| Help links reach the right command. Rich, plain and redirected help preserve the same fenced examples. Version and help work without a home directory. | [flags][s-flags], [help_render][s-help_render] | D113, D116, R005, R033, R056, R065, R074<br>`3d13d92` `55acacc` `919e613` `f95422e` `8c88e7d` `5ae67d0` `4886b44` `69536c0` `b651fbd` `24c1afb` `bfc51a9` `850541d` `9501d51` |
| Choose the nearest project or the right native home, validate cache limits in full, and keep configuration and undo in that scope. | [state][s-state] | D36, D93, D95, D97, D127<br>`1bc9e1e` `751f87d` `a15d60e` `4bbde6d` `9cf7ed8` `c1bf4d3` `f380b24` |
| A first edit enables tracking even before init. Invalid names fail before registration or configuration changes. | [state][s-state], [authors][s-authors] | D6, D35, D54, D124, D127<br>`cd997e4` `0d1c35b` `e7749bc` `a7be804` `9cf7ed8` |
| Resolve saved authors uniquely, reserve orphaned IDs and retain child author tables. Ambiguity cannot displace a good snapshot. | [authors][s-authors], [locations][s-locations] | D54, D64, D89, D124, R067<br>`1430912` `9434df5` `e5a8f98` `ea2e069` `5607b76` `c746b5f` |
| Keep unknown content, physical lines and saved-byte identity. Only Preview recovers damaged boundaries. Invalid UTF-8 and partial documents cannot yield partial edits. | [format][s-format], [windows][s-windows], [document][s-document], [diagnostics][s-diagnostics] | D6–11, D19, D36, R002, R021, R051<br>`a55c68a` `97a0fa1` `f4a74da` |
| Load classes, inputs, modules and local overrides in declaration order. Honor negative levels, removals, copies and quoted counters. Fall back without inventing a missing class. | [layouts][s-layouts], [counters][s-counters] | D16, D56, R008<br>`1b12a78` `7ce4af4` `507fa87` `fb32f50` `7a368a5` `5d341d4` `08b6841` `f39ef25` `df5e586` |
| Resolve relative and direct databases consistently. Unicode searches use the last cleaned record, never an absent field or text inside another field. | [bibliography][s-bibliography] | D14, D21, D109, R052<br>`7139ef6` `e2cd126` `3eb9f5d` `97a0fa1` `813bc38` |
| Preserve Windows drives, spaces and client IDs on the wire. Ignore unrelated replies and bound the wait. | [refresh][s-refresh], [win_refresh][s-win_refresh] | D28, D75, D82, D87, D128, R014<br>`27fabaf` `32df306` `cefb6d9` `fd08313` `a49a8fd` `2bb4b28` `ed824c6` `a97f285` |
| Require a confirmed switch before saving. A delayed reload and an explicit error after a successful edit require different reports. | [win_refresh][s-win_refresh] | D128, TR61<br>`f1faa90` `89a67f0` `4fa93c9` `6fefc7d` |
| Repeated installs, refused replacements and restores must preserve the original file. Use inert fixtures with a fake Qt version. | [patch][s-patch] | Windows patch<br>`a32da0b` |

## Selectors, search and reports

| Previously failing behavior and current rule | Properties | History |
| --- | --- | --- |
| Parse quoted brackets, commas and parentheses as content. Malformed ordinals, missing tags, unfinished arms and invalid subexpressions cannot broaden a mutation. | [selectors][s-selectors] | D5–8, D15, D39, D41, D43, D55, D112, D118, D127<br>`abedb61` `a51ebf1` `265b366` `fe0cc97` `1e5928e` `66f39f8` `5ae67d0` `9cf7ed8` `2f9d208` `3b4ef76` |
| Count paths through overlapping sibling ranges before deduplication. Nested boundaries stay within their anchor and positions compose in query order. | [selectors][s-selectors] | D52–55, D104–105, D119<br>`98d6e4c` `97bb9e7` `4a405c2` `5beb4ae` `5ae67d0` `725ac2c` `2f9d208` |
| An exclusion sees its own paragraph and descendants. Inherited styles and revisions work in nested tests. Each arm opts into notes and branches independently. | [selectors][s-selectors], [scan][s-scan], [text_utils][s-text_utils] | D87, D92–93, D96, D99, D115<br>`0b54be6` `3fa9fec` `4bbde6d` `d046a51` `1b6a419` `f3b3462` `fd08313` `53699bf` |
| A phrase may cross formatting runs within one revision. It cannot mix deleted and inserted prose or cross inset owners. | [selectors][s-selectors], [find][s-find], [literal matches][s-literal] | D75, D77, D90, R067–068<br>`eddde9b` `657a0ea` `2bb4b28` `1ae01e8` `5f46d79` `8e7dc28` |
| Shallow dumps project the full tracked tree. Count, read and scoped results preserve subtype counts, order, annotations and parser failures. | [read][s-read], [page replay][s-replay], [dump][s-dump] | D26, D34, D46, D62, D76, D84, D156<br>`9c32131` `6d43cd3` `b72a542` `16552c3` `8903402` `baef6ff` `b5df5d9` `d79641d` `48cd0bf` |
| Text reads preserve change markers, direct ERT, status lines and inset summaries. Large-output warnings count the actual formatted text. | [read][s-read], [insets][s-insets] | D38–40, D45, D69, D100–101, D110, D137, R066<br>`265b366` `f5a34c9` `cc3dfc0` `e753a8d` `a1ec384` `5e2f980` `6129534` `bbcf713` `c2cc5fc` |
| Search handles Unicode offsets, overlapping whole words, hidden scopes, escaped literal patterns and sparse hits. Addresses and source lines refer to saved occurrences. | [find][s-find], [search windows][s-search-windows], [block addresses][s-blocks], [locations][s-locations] | R068, R072<br>`5f46d79` `1e480ad` |
| Signed depth limits use absolute heading levels, including Part at −1. Filtering and scope keep the correct ancestors. A single pick has the same global position as its full list, including changes on table axes. | [outline][s-outline], [picks][s-picks], [outline parents][s-ancestry] | D83, R069–071<br>`e27e2d1` `cefb6d9` `6abf17b` `062524b` |
| Duplicate labels, partial includes, foreign files and TeX evidence have distinct effects on numbering, confidence and reference counts. | [audit][s-audit], [counters][s-counters] | R071<br>`df5e586` `062524b` `c746b5f` |
| Optional saved lines and scalar offsets distinguish repeated labels, aligned rows, edited blocks and restored content. | [locations][s-locations], [affected parents][s-parents], [audit][s-audit] | R072<br>`1e480ad` `8a16368` `c746b5f` |

## Editing, tracking and undo

| Previously failing behavior and current rule | Properties | History |
| --- | --- | --- |
| Reject empty or partial content, structural targets, invalid destinations and unsafe keys across the complete selection. Raw fragments keep all their blocks and spacing. | [insert][s-insert] | D5–13, D16, D19–20, D26, D29, D105<br>`81fa3a7` `7d00da4` `309ff99` `5beb4ae` `92fce89` `b5df5d9` `a946bc5` `f0b8848` |
| Warn once for each unknown raw inset type or command in the payload. Invalid properties fail a whole batch without emitting success warnings. | [insert][s-insert] | D19, D31, D48, D60–61<br>`651a5ab` `1d3a202` `680fd25` `6464c89` `3559b8e` |
| Apply multi-block payloads in order, once per original target, even for prepend, split and nested sibling anchors. Count the anchors and the inserted blocks separately. | [insert][s-insert] | D33, D59–65, D120<br>`00bd496` `6464c89` `3559b8e` `8903402` `435e7bf` `cbdfdc7` `db7c3d1` `d1722fd` `8a16368` |
| Split inside pending changes or at a run boundary without reauthoring neighboring prose or insets. Check missing and ambiguous targets before writing. | [insert][s-insert], [insets][s-insets] | D69, D85, D87, D108, D121–122, D124<br>`e753a8d` `d38c47a` `fd08313` `be2f012` `e26b4ff` `a7be804` `ebcb3c6` `da3d51e` |
| Never write review markers into headers, preambles or command parameters. Preserve blank lines and LyX escaping. Literal arguments cannot turn into commands. | [insets][s-insets], [insert][s-insert] | D11, D74, D81, D111, D124, R066–067<br>`65061ac` `cefb6d9` `b789880` `a7be804` `bbcf713` `1ae01e8` `ac94505` |
| Find and replace once at original offsets. Respect selected text, revisions, other authors and styles across wrapped runs without swallowing an adjacent inset. | [direct search][s-direct], [edits][s-edits], [insets][s-insets] | D37, D53, D77, D91, D93–94, D98, D106<br>`f028c62` `97bb9e7` `eddde9b` `657a0ea` `4b53331` `4bbde6d` `5efcb19` `5774a43` `6a83dac` |
| Only suggest opening hidden scopes for a miss when no visible occurrence exists. Generic prose edits stay outside private text. | [insets][s-insets], [find][s-find] | D99, R066, R068<br>`6fe95f8` `d046a51` `bbcf713` `5f46d79` |
| Plain set retains embedded content, warns on ambiguous placement and changes the intended span. Overlapping arms and repeated edits preserve the reviewer and saved order. | [edits][s-edits], [insets][s-insets] | D27, D31, D51, D84–90, R067<br>`7c06487` `dbb32e2` `1cd6339` `87cfbf6` `4c738ca` `062f053` `e5a8f98` `e77afb4` `1ae01e8` `406dbef` |
| Combine repeated insertions by one reviewer using the latest date. Preserve adjacent deletions, other authors and shared closers, including nested ownership. | [flatten][s-flatten], [traversal][s-traversal], [text_utils][s-text_utils], [tracked_changes][s-tracked_changes] | D78, D85, D120–122<br>`c040f54` `3bf3c49` `d38c47a` `e26b4ff` `d1722fd` `be2f012` |
| Deleting an insertion by its author removes it. Deleting accepted or foreign text marks it once, preserves earlier deletions and folds formatting without deleting an empty target twice. | [deletes][s-deletes], [edits][s-edits] | D123–126, R067<br>`5298904` `7453656` `1954e16` `406dbef` `c746b5f` |
| Respect saved terminal paragraph breaks in replacements. Replaying a rejected break joins only paragraphs belonging to the same text. | [edits][s-edits], [undo][s-undo] | R067, R073<br>`ea2e069` `406dbef` `c746b5f` |
| Clip complete characters after trimming and identify the real property and match counts. Warnings belong to the JSON result. | [edits][s-edits], [audit][s-audit] | D47–48, D59–62<br>`6464c89` `3559b8e` `8903402` `680fd25` `33fbe66` `c6803bc` |
| Snapshots restore exact content and author headers. Identical edits in different files, blocked storage, a stale document or a no-op cannot silently substitute a different undo. | [undo][s-undo], [snapshot paths][s-paths], [state][s-state] | D78–80, D84, D94–95, R061<br>`3bf3c49` `22bad3c` `1bb7e26` `aca8979` `16552c3` `4b53331` `a15d60e` `6d43cd3` `ef52e84` `8a16368` `406dbef` |
| Replay only the chosen reviewer's changes, preserve other reviewers and explain zero or partial results. Cross-author replacements follow the LyX reject chain. | [undo][s-undo] | D57, D75, D85, D102–103, D127<br>`11e2e19` `2bb4b28` `d38c47a` `19ddba5` `d94c454` `9cf7ed8` `c746b5f` `af9ddb8` |

## Tables and captions

| Previously failing behavior and current rule | Properties | History |
| --- | --- | --- |
| Grid coordinates use physical dimensions, even with partial metadata. Sparse and dense edits keep untouched cells, graphics, footnotes and recoverable review state. | [tables][s-tables] | R049, R054–058, R070<br>`b352051` `9796e6e` `a3b5029` `1517289` `8efb596` `3ce2d37` |
| Row and column changes stay visible. Rejection preserves other reviewers and the last line, and promotes surviving merged cells. | [tables][s-tables], [outline][s-outline] | R054–055, R070<br>`9796e6e` `a3b5029` `1517289` `3ce2d37` `c746b5f` |
| Read or mutate exactly one grid. Reject conflicting pickers, unused payloads and invalid indexes before touching the document. | [tables][s-tables] | R057–058, R070, R074<br>`3ce2d37` `8efb596` `4886b44` |
| Merged cells, partial rows, separators, decimal alignment, colors and exact attribute names stay local to the intended physical cells. | [tabular][s-tabular], [tables][s-tables] | D129, R047<br>`a39e2bc` `0c88dbe` `9145a64` `19e4ce5` |
| Longtable headers share a number. Each caption and cell maps to its own source layout and table. | [mapping][s-mapping], [floats][s-floats] | D142, R046–047<br>`925f904` `a39e2bc` `0c88dbe` `064a9ed` |
| Wraps, listings, subfloats and boxes keep their counters, captions and anchors in order. Deleted items cannot claim the next active destination. | [floats][s-floats], [audit][s-audit] | D129, D152<br>`af6f946` `f674794` `d7fc91c` `19e4ce5` `1d84251` `a34c461` `2204e2f` `300becd` `f602152` |

## Preview content and navigation

| Previously failing behavior and current rule | Properties | History |
| --- | --- | --- |
| Preserve front matter, layout classes, special characters and overlapping fonts. Honor branch inversion, phantom links and page chrome rules. | [flow][s-flow], [branches][s-branches], [inline][s-inline] | D129–130<br>`6d84c59` `9145a64` `85dcf88` `253027d` `4f1dcc1` `4704bf7` `8ef4178` `a3c6f56` |
| Book, appendix, theorem and list counters respect parent resets and list breaks. Local declarations and included files share the right numbering series. | [environments][s-environments], [counters][s-counters], [lists][s-lists], [layouts][s-layouts] | D129, D152<br>`35477f0` `aa71b5c` `af6f946` `997c0ff` `85dcf88` `9145a64` `1e32919` |
| Default direction, explicit alignment, fonts, language, quotation marks and character boundaries survive locally styled text and includes. | [direction][s-direction], [inline][s-inline], [typography][s-typography] | D129, R040–041, R063<br>`008c0ac` `2625fdf` `336c292` `4704bf7` `34e73d5` |
| Disclosure labels and bodies stay with their owner. Distinguish short titles, overlays, IPA ties, title notes, private notes and content in graphic boxes. | [disclosures][s-disclosures], [arguments][s-arguments], [typography][s-typography] | D130–133, R048<br>`5eacc02` `2519542` `9ebef06` `4e0be00` `73f94d3` `b1906f3` `f4fb06c` `a79ebcb` `d948076` `0ccc431` `f958b12` `e027b9f` `386f9dc` |
| Allow safe Flex wrappers and inherited labels without losing unknown or Unicode content, escaping user-defined markup. | [flex][s-flex], [arguments][s-arguments] | D130, D132<br>`a495076` `64c7728` `93d1a95` `40139bb` `cd339df` `1e32919` `d948076` `34e73d5` |
| Keep index and nomenclature sort keys, nested descriptions, see references, occurrences and destinations distinct. | [catalog][s-catalog] | D129–133, R038–039<br>`a1c1bab` `476b1c5` `55d4746` `1d84251` `300becd` `5eacc02` `2519542` |
| Keep unique links for repeated headings, labels and equations. Name references and public titles exclude inactive or deleted prose and private notes. | [navigation][s-navigation], [titles][s-titles] | D129–131, R021<br>`6bac1d3` `336c292` `9145a64` `64fadf5` `300becd` `0152eb3` `c746b5f` `9a77ce0` |
| Preserve per-key notes and duplicate keys in chips, honor the active engine and deduplicate the generated bibliography in stable order. | [bibliography][s-bibliography], [citations][s-citations] | D129, D132, R052–053<br>`997c0ff` `55d4746` `34e73d5` `64fadf5` `a495076` `97a0fa1` `25c63c2` `7139ef6` |
| Resolve the actual command and arguments, aliases, keyboard modifiers and binding overrides. A shared icon retains its identity. | [icons][s-icons], [shortcuts][s-shortcuts] | D130, R004, R031<br>`89758a2` `7b27f1b` `93d1a95` `31acedd` |
| Use display scale, wrap width, PDF crop box and first page. Keep literal filenames and avoid inheriting metadata from nested graphics. | [graphics][s-graphics] | D129, D148, R041, R043–044<br>`2204e2f` `64fadf5` `2625fdf` `d4a59b9` `6bf724e` `0d75a05` |
| Validate complete rasters, publish atomically, respect cache limits, retain live assets and transfer a repeated icon only once. | [raster][s-raster] | R031, R044<br>`31acedd` `0497f91` `0c2cb20` |
| Keep author runs in source order with their first timestamp, including child authors. Only fully deleted paragraphs disappear in clean view. | [inline][s-inline], [disclosures][s-disclosures], [locations][s-locations] | D133, R073<br>`f4fb06c` `b12d6d4` `7951b28` `c746b5f` |
| Recovery preserves saved-file identity and ordered diagnostics. Unsupported content stays visible. | [diagnostics][s-diagnostics], [format][s-format] | D132, R051<br>`97a0fa1` `b12d6d4` `a495076` `0c2cb20` |

## Math

| Previously failing behavior and current rule | Properties | History |
| --- | --- | --- |
| Parse complete macro definitions and arguments across line breaks. Bound cycles, depth and wide expansion, and preserve the original formula on fallback. | [math][s-math], [preview][s-preview] | D130, D132<br>`c4140c6` `a495076` `64c7728` `e7449f2` |
| Unicode fonts, delimiters, empty displays, matrix cells, explicit groups, tags and nested alignments preserve formulas and row boundaries. | [math][s-math], [notation][s-notation] | D129, D153–154<br>`d1d3682` `ec53616` `2e00739` `cf55ee5` `31523c8` `a34c461` `34e73d5` `b12d6d4` |
| Keep bond, arrow, diagram, fraction, color and enclosure arguments attached to the right atoms, including Unicode chemical labels. | [notation][s-notation], [math][s-math] | D129–130<br>`5a29b06` `c4140c6` `93d1a95` `2e00739` `e7449f2` `cf55ee5` `31523c8` |
| Only numbered environments consume numbers. Suppression, subequations and multiple rows retain their own labels, links and tags. | [equations][s-equations], [navigation][s-navigation], [preview][s-preview] | D129<br>`1d5d038` `3f21fc7` `2e669d9` `2e00739` `300becd` `a34c461` `19e4ce5` |

## Preview transport, editor and panels

| Previously failing behavior and current rule | Properties | History |
| --- | --- | --- |
| Resolve every source token to its own query target in nested, repeated and included content, including table headers, captions, code and formulas. | [mapping][s-mapping], [locations][s-locations], [preview][s-preview] | D134–144<br>`7cc96a4` `dc60528` `ae14160` `f395584` `480a079` `8d4e034` `064a9ed` `9a8e149` `154db96` `c2cc5fc` |
| Jump to the correct heading, equation, label or caption in the saved master. Fall back to source scanning for older results. | [outlineProvider][s-outlineProvider], [extensionHost][s-extensionHost] | D131, D140, D145, R072<br>`8276f0c` `0152eb3` `6203094` `b858225` `1e480ad` |
| Map included occurrences to the correct saved file and digest. Publish a complete sidecar through replacements, file moves, stale events and dismissals. | [liveSelection][s-liveSelection], [previewSession][s-previewSession] | D136, D145–146, R059<br>`ae14160` `2dcc0be` `6203094` `9b0ea21` `b4dc823` |
| Keep the focused document, panel and outline together. Share and cancel renders by file, coalesce saves and ignore messages from obsolete pages. | [extensionHost][s-extensionHost], [previewRoster][s-previewRoster], [fsPath][s-fsPath] | D132, R042<br>`22ed32f` `a79ebcb` `b2b59f0` `b858225` `0c2cb20` `5d8fb6b` `a2c13a8` |
| Bound byte streams and reject malformed results before publishing. Retain the previous page and navigation after cancellation, errors or stale completion. | [previewSession][s-previewSession], [lqRunner][s-lqRunner], [Preview process][s-preview-process], [webview][s-webview] | D132, R051<br>`22ed32f` `b858225` `b12d6d4` `97a0fa1` |
| Bound outline retention, canonicalize aliases and refresh stale tree rows on demand. | [outlineProvider][s-outlineProvider], [fsPath][s-fsPath], [extensionHost][s-extensionHost] | D132, R042<br>`22ed32f` `0152eb3` `b858225` |
| Selections respect visible source spans and generated content, including drags in either direction. Dismissals cannot revive a stale selection. | [webview][s-webview], [liveSelection][s-liveSelection] | D133–146<br>`09069a2` `6203094` `9b0ea21` `7cc96a4` `0081413` |
| Group changes by author, recompute visibility on repeated toggles and reveal a surviving paragraph for a hidden change. | [webview][s-webview], [extensionHost][s-extensionHost] | R073<br>`06b84de` `7951b28` `c746b5f` `b12d6d4` |
| Opening notes, disclosures and footnotes does not leak paragraph styles. Preserve figure notes, table baselines, full-width boxes and caption alignment. | [webviewLayout][s-webviewLayout] | D131, D150–151, R045, R047–048, R050<br>`82bd666` `d8e0147` `9ebef06` `4e0be00` `b1906f3` `1ce79e4` `a08aaf5` `0ccc431` `a39e2bc` |
| Use available width, keep multi-row floats and captions together and align wraps, generated lists and appendix labels. | [webviewLayout][s-webviewLayout], [direction][s-direction] | D152, R040, R043, R073<br>`ad7b7b4` `85de6a8` `aa90a08` `6bf724e` `2625fdf` `af6f946` `9a77ce0` |
| Launch the chosen local file once, respecting save cancellation and the Windows window flag. Use a mock launcher. | [lyxOpen][s-lyxOpen], [extensionHost][s-extensionHost] | R062<br>`678adbc` `b858225` |
| Keep managed updates independent of local overrides. Detect file aliases, verify streamed downloads and preserve working files offline or on failure. | [lqEnsure][s-lqEnsure], [fsPath][s-fsPath] | D148, D155, R034–036<br>`3065de6` `4bc8fb4` `9824668` `76f6943` `0d75a05` `b858225` `4087f5c` |
| Match contributed files to workspace activation and editor selection. Map only supported platform pairs to the release matrix and filename suffixes. | [packaging][s-packaging] | D148–149, D155<br>`fc27d45` `0d75a05` `76f6943` `4fa93c9` |

## Scope of the audit

- The tests for the removed `new` command check that blank destinations and missing templates cannot create files. The old automatic developer-binary selection (`f266022`) was superseded by explicit managed and unmanaged paths. The current path resolution and aliasing properties cover that boundary. The old selection MCP, Deno comparison harness and parse cache have no active implementation. Their replacements are covered by the selection, saved-byte, parse and undo suites.
- The Windows pipe checks simulate the behavior expected at the lq end of the patched server (`8971717`, `a299177`). They do not compile or exercise the upstream C++ server. The swap check stubs the Qt version and uses only dummy files. CSS and interaction tests inspect DOM state and rules. They do not measure pixel rendering or launch a desktop.
- Documentation-only changes, fixtures, CI, lint, formatting and removed dead code have no independent runtime property. This includes `8d3f87f`, `c9bd49e`, `bb759f6`, `7072a03`, `050cb6c`, `dbff1a1`, `2efc7ef`, `182f4ba` and `10539fa`. For `18179a0` the index follows the replacement schema implementation. Existing repository, help, packaging and example tests still check static contracts.
- The index describes the evidence available in this checkout. It cannot establish coverage of unrecorded failures. Timing and peak memory need separate measurements on the same machine.

[s-arguments]: properties/arguments.rs
[s-audit]: properties/audit.rs
[s-authors]: properties/authors.rs
[s-bibliography]: properties/bibliography.rs
[s-branches]: properties/branches.rs
[s-catalog]: properties/catalog.rs
[s-citations]: properties/citations.rs
[s-counters]: properties/counters.rs
[s-deletes]: properties/deletes.rs
[s-diagnostics]: properties/diagnostics.rs
[s-direction]: properties/direction.rs
[s-disclosures]: properties/disclosures.rs
[s-dump]: properties/dump.rs
[s-edits]: properties/edits.rs
[s-environments]: properties/environments.rs
[s-equations]: properties/equations.rs
[s-extensionHost]: ../lyx_preview/src/extensionHost.test.ts
[s-find]: properties/find.rs
[s-flags]: properties/flags.rs
[s-flatten]: properties/flatten.rs
[s-flex]: properties/flex.rs
[s-floats]: properties/floats.rs
[s-flow]: properties/flow.rs
[s-document]: ../src/ast/tests.rs
[s-format]: properties/format.rs
[s-fsPath]: ../lyx_preview/src/fsPath.test.ts
[s-graphics]: properties/graphics.rs
[s-help_render]: ../src/help_render.rs
[s-icons]: properties/icons.rs
[s-inline]: properties/inline.rs
[s-insert]: properties/insert.rs
[s-insets]: properties/insets.rs
[s-layouts]: properties/layouts.rs
[s-lists]: properties/lists.rs
[s-liveSelection]: ../lyx_preview/src/liveSelection.test.ts
[s-locations]: properties/locations.rs
[s-lqEnsure]: ../lyx_preview/src/lqEnsure.test.ts
[s-preview-process]: properties/preview_process.rs
[s-lqRunner]: ../lyx_preview/src/lqRunner.test.ts
[s-lyxOpen]: ../lyx_preview/src/lyxOpen.test.ts
[s-mapping]: properties/mapping.rs
[s-math]: properties/math.rs
[s-navigation]: properties/navigation.rs
[s-notation]: properties/notation.rs
[s-outline]: properties/outline.rs
[s-outlineProvider]: ../lyx_preview/src/outlineProvider.test.ts
[s-packaging]: ../lyx_preview/src/packaging.test.ts
[s-patch]: properties/patch.rs
[s-picks]: properties/picks.rs
[s-preview]: properties/preview.rs
[s-previewRoster]: ../lyx_preview/src/previewRoster.test.ts
[s-previewSession]: ../lyx_preview/src/previewSession.test.ts
[s-raster]: ../src/preview/graphics.rs
[s-replay]: ../src/cli/projection/tests.rs
[s-read]: properties/read.rs
[s-refresh]: properties/refresh.rs
[s-scan]: ../src/query/scan/tests.rs
[s-blocks]: ../src/address/blocks.rs
[s-ancestry]: ../src/cli/outline/selection.rs
[s-parents]: ../src/cli/locations.rs
[s-paths]: ../src/undo/tests.rs
[s-search-windows]: ../src/cli/find/scan/tests.rs
[s-selectors]: properties/selectors.rs
[s-shortcuts]: properties/shortcuts.rs
[s-state]: properties/state.rs
[s-tables]: properties/tables.rs
[s-tabular]: properties/tabular.rs
[s-literal]: ../src/text_utils/literal.rs
[s-direct]: ../src/text_utils/direct/tests.rs
[s-text_utils]: ../src/text_utils.rs
[s-titles]: properties/titles.rs
[s-tracked_changes]: ../src/tracked_changes.rs
[s-traversal]: ../src/traversal.rs
[s-typography]: properties/typography.rs
[s-undo]: properties/undo.rs
[s-webview]: ../lyx_preview/src/webview.test.ts
[s-webviewLayout]: ../lyx_preview/src/webviewLayout.test.ts
[s-win_refresh]: properties/win_refresh.rs
[s-windows]: ../src/parser/stream.rs
