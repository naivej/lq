# Run from the crate with PowerShell 7 after cargo build --release.
# Pass two executables to interleave their runs on exactly the same inputs.
param(
    [string[]] $Binary = @("target/release/lq"),
    [ValidateRange(1,100)] [int] $Samples = 6,
    [string] $Filter = '.',
    [switch] $LongRanges,
    [switch] $DeepPreview,
    [switch] $LargeReports,
    [switch] $LargeReads,
    [switch] $LargeEdits,
    [switch] $KeepInputs,
    [Alias('InstalledCitations')]
    [switch] $InstalledLyX
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$executables = @(foreach ($path in $Binary) {
    if ($IsWindows -and !$path.EndsWith('.exe')) { $path += '.exe' }
    Get-Item -LiteralPath $path
})
$measure = New-Item -ItemType Directory -Path (Join-Path $root 'target/measure') -Force
$run = 'run-' + [Guid]::NewGuid().ToString('N')
$dir = (New-Item -ItemType Directory -Path (Join-Path $measure $run)).FullName
# Keep inputs identical but give each build its own cache and undo history.
# Otherwise one build pays for migrating the previous one's snapshots.
$workspaces = @{}
foreach ($exe in $executables) {
    $cwd = Join-Path $dir "build-$($workspaces.Count)"
    $null = New-Item -ItemType Directory -Path "$cwd/.lq" -Force
    $workspaces[$exe.FullName] = $cwd
}
$guide = Join-Path $root 'tests/fixtures/Help/UserGuide.lyx'
$large = Join-Path $dir 'paragraphs.lyx'
$body = "\begin_layout Standard`nAn ordinary paragraph with a repeated word and more text.`n\end_layout`n" * 20000
Set-Content -LiteralPath $large -Encoding utf8NoBOM -Value @"
#LyX
\lyxformat 643
\begin_document
\begin_header
\textclass article
\end_header
\begin_body
$($body)\end_body
\end_document
"@
# Preview tests whether the paragraph after a list continues that list.
$lists = Join-Path $dir 'lists.lyx'
$alternating = "\begin_layout Itemize`nList item`n\end_layout`n\begin_layout Standard`nBody`n\end_layout`n" * 3000
$sample = Get-Content -LiteralPath $large -Raw
$sparseEdit = Join-Path $dir 'single-hit.lyx'
if ('20k sparse replace' -match $Filter -or '20k sparse undo' -match $Filter) {
    $hit = $sample.IndexOf('repeated', [int]($sample.Length / 2))
    Set-Content -LiteralPath $sparseEdit -Encoding utf8NoBOM -NoNewline -Value $sample.Insert($hit, 'specific ')
}
Set-Content -LiteralPath $lists -Encoding utf8NoBOM -Value $sample.Replace($body, $alternating)
# Normal lists need bare numbers even if no reference in the document
# needs a formatted item name.
$enumeration = Join-Path $dir 'numbered-items.lyx'
if ('20k list items' -match $Filter) {
    Set-Content -LiteralPath $enumeration -Encoding utf8NoBOM -Value $sample.Replace('\begin_layout Standard', '\begin_layout Enumerate')
}
# Each list ends at a box containing the next list. Rendering even one
# paragraph twice at a boundary previously doubled work at every level.
$nested = Join-Path $dir 'nested.lyx'
$item = "\begin_layout Itemize`nAn item`n\end_layout`n"
$boxes = @'
\begin_layout Standard
\begin_inset Float figure
status collapsed
\begin_layout Plain Layout
\begin_inset Caption Standard
status collapsed
\begin_layout Plain Layout
TestCaption
\end_layout
\end_inset
\end_layout
\begin_layout Plain Layout
Body text
\end_layout
\end_inset
\end_layout
'@
for ($i = 0; $i -lt 16; $i++) {
    $boxes = $item + "\begin_layout Standard`n\begin_inset Box Boxed`nstatus collapsed`n`n$boxes`n\end_inset`n\end_layout"
}
Set-Content -LiteralPath $nested -Encoding utf8NoBOM -Value $sample.Replace($body, "$item$boxes`n")
# Save one large paragraph below 20 nested containers. Deleting every
# layout used to serialize the same text once per selected ancestor.
$deepDelete = Join-Path $dir 'deep-delete.lyx'
if ('20 untracked boxes' -match $Filter -or '20 untracked boxes undo' -match $Filter -or '20 boxes preview pipe' -match $Filter) {
    $open = "\begin_inset Box Frameless`nstatus open`n`n\begin_layout Plain Layout`n" * 20
    $close = "\end_layout`n`n\end_inset`n" * 20
    $text = 'prose with repeated words. ' * 40000
    $deepBody = "\begin_layout Standard`n$open$text`n$($close)\end_layout`n\begin_layout Section`nsentinel`n\end_layout`n"
    Set-Content -LiteralPath $deepDelete -Encoding utf8NoBOM -Value $sample.Replace($body, $deepBody)
}
# The byte count grows only by the markup for each additional box.
# This exposes a renderer that copies its entire body in each wrapper.
$boxedText = Join-Path $dir 'boxed-prose.lyx'
if ($DeepPreview) {
    $open = "\begin_inset Box Frameless`nstatus open`n`n\begin_layout Plain Layout`n" * 80
    $close = "\end_layout`n`n\end_inset`n" * 80
    $text = 'prose with repeated words. ' * 200000
    $nestedBody = "\begin_layout Standard`n$open$text`n$($close)\end_layout`n"
    Set-Content -LiteralPath $boxedText -Encoding utf8NoBOM -Value $sample.Replace($body, $nestedBody)
}
# A search through nested boxes should inspect the innermost prose once,
# even when each enclosing layout excludes paragraphs containing a word.
$nestedText = Join-Path $dir 'nested-prose.lyx'
if ('16 nested exclusions' -match $Filter -or '16 nested find' -match $Filter -or '16 nested count' -match $Filter) {
    $prose = "\emph on`nRevised`n\emph default`n draft.`n" * 3000
    $content = $boxes.Replace("Body text", $prose)
    Set-Content -LiteralPath $nestedText -Encoding utf8NoBOM -Value $sample.Replace($body, "$content`n")
}
# The document language follows the preamble. Each paragraph needs its
# direction, even when its own first character overrides that language.
$preamble = Join-Path $dir 'preamble.lyx'
$lines = "% Package setup and layout notes.`n" * 4000
$header = "\begin_preamble`n$($lines)\end_preamble`n\language english`n\end_header"
$paragraphs = "\begin_layout Standard`nResearch notes.`n\end_layout`n" * 4000
$paperText = $sample.Replace($body, $paragraphs).Replace('\end_header', $header)
Set-Content -LiteralPath $preamble -Encoding utf8NoBOM -Value $paperText
# An imported document may use unsupported insets. Repeated occurrences
# of the same kind share a warning and a navigation diagnostic.
$unknown = Join-Path $dir 'unknown.lyx'
if ('8k unsupported insets' -match $Filter) {
    $insets = foreach ($i in 0..7999) {
        "\begin_inset Custom $i`n\begin_layout Plain Layout`nText$i`n\end_layout`n\end_inset`n"
    }
    $content = "\begin_layout Standard`n" + ($insets -join '') + "\end_layout`n"
    Set-Content -LiteralPath $unknown -Encoding utf8NoBOM -Value $sample.Replace($body, $content)
}
# Each style has its own numbering. Advancing a counter should only reset
# its descendants, even in a file with many independent sequences.
$counterFile = Join-Path $dir 'sequences.lyx'
if ('20k numbered layouts' -match $Filter -or '20k numbered audit' -match $Filter) {
    $seriesDirectives = foreach ($i in 1..400) {
        "Counter id$i`n Within section`nEnd`nStyle Series$i`n LatexType Command`n LabelCounter id$i`nEnd`n"
    }
    $seriesStyles = "\begin_local_layout`nFormat 111`n" + ($seriesDirectives -join '') + "\end_local_layout`n\end_header"
    $seriesBody = foreach ($i in 1..400) {
        "\begin_layout Series$i`nEntry`n\end_layout`n"
    }
    $content = "\begin_layout Section`nSeries`n\end_layout`n" + (($seriesBody -join '') * 50)
    Set-Content -LiteralPath $counterFile -Encoding utf8NoBOM -Value $sample.Replace($body, $content).Replace('\end_header', $seriesStyles)
}
# Repeated inline notation and unique numbered display rows exercise
# different costs. Navigation and labels belong to individual occurrences.
$notation = Join-Path $dir 'notation.lyx'
$rows = Join-Path $dir 'aligned.lyx'
$symbols = @'
\begin_layout Standard
For every
\begin_inset Formula $\boldsymbol{x}_{i}$
\end_inset
 in
\begin_inset Formula $\mathbb{R}^{d}$
\end_inset
 we compute
\begin_inset Formula $\frac{\exp(\beta^{T}\boldsymbol{x}_{i})}{\sum_{j=1}^{n}\exp(\beta^{T}\boldsymbol{x}_{j})}$
\end_inset
.
\end_layout
'@
Set-Content -LiteralPath $notation -Encoding utf8NoBOM -Value $sample.Replace($body, (($symbols + [char]10) * 3000))
if ('3k aligned rows' -match $Filter -or '3k equation lists' -match $Filter -or '3k equation pick' -match $Filter) {
    $lines = foreach ($i in 1..3000) { "x_{$i}&=\frac{1}{$i}\label{eq:$i}" }
    $aligned = "\begin_layout Standard`n\begin_inset Formula`n\begin{align}`n" +
        ($lines -join "\\`n") + "`n\end{align}`n\end_inset`n\end_layout`n"
    Set-Content -LiteralPath $rows -Encoding utf8NoBOM -Value $sample.Replace($body, $aligned)
}
# A single generated expression or matrix can have many more atoms than
# a document of small formulas. Neither case benefits from formula reuse.
$longSum = Join-Path $dir 'longsum.lyx'
$matrix = Join-Path $dir 'matrix.lyx'
if ('192k math atoms' -match $Filter) {
    $terms = ("x+y+" * 48000) + "z"
    $display = "\begin_layout Standard`n\begin_inset Formula \[$terms\]`n\end_inset`n\end_layout`n"
    Set-Content -LiteralPath $longSum -Encoding utf8NoBOM -Value $sample.Replace($body, $display)
}
if ('64k matrix cells' -match $Filter) {
    $sequence = ("x & " * 255) + "x"
    $cells = (("$sequence\\`n" * 255) + $sequence)
    $display = "\begin_layout Standard`n\begin_inset Formula \[\begin{pmatrix}`n" +
        "$cells`n\end{pmatrix}\]`n\end_inset`n\end_layout`n"
    Set-Content -LiteralPath $matrix -Encoding utf8NoBOM -Value $sample.Replace($body, $display)
}
# Repeated input of a common subdocument. The same source has a distinct
# counter context, mapping and set of anchors at each occurrence.
$master = Join-Path $dir 'master.lyx'
$child = Join-Path $dir 'shared.lyx'
$section = "\begin_layout Section`nCommon heading`n\end_layout`n"
$section += "\begin_layout Standard`nA shared paragraph with some text.`n\end_layout`n" * 149
$include = "\begin_layout Standard`n\begin_inset CommandInset include`nLatexCommand input`nfilename `"shared.lyx`"`n\end_inset`n\end_layout`n"
Set-Content -LiteralPath $child -Encoding utf8NoBOM -Value $sample.Replace($body, $section)
Set-Content -LiteralPath $master -Encoding utf8NoBOM -Value $sample.Replace($body, ($include * 80))
$chain = Join-Path $dir 'chain.lyx'
$paragraphs = "\begin_layout Standard`ntext`n\end_layout`n" * 300
Set-Content -LiteralPath $chain -Encoding utf8NoBOM -Value $sample.Replace($body, $paragraphs)
$styled = Join-Path $dir 'styled.lyx'
$runs = "\begin_layout Standard`n" + ("\emph on`nold`n\emph default`n.`n" * 12000) + "\end_layout`n"
Set-Content -LiteralPath $styled -Encoding utf8NoBOM -Value $sample.Replace($body, $runs)
# Deep inline formatting continues through a footnote and toggles back
# to one of two familiar states in each paragraph. The selector asks for
# two of the styles. Both visible and deleted runs exercise the query plan.
$rich = Join-Path $dir 'styled-notes.lyx'
$private = Join-Path $dir 'private-notes.lyx'
$richWorkloads = @(
    '12k styled notes', '12k text count', '12k raw text', '12k note count', '12k note find', '12k note sparse', '12k note hits',
    '12k footnote preview pipe', '12k private preview pipe', '12k private note search', '12k private note audit',
    '12k scoped search', '12k scoped count', '12k scoped filter', '12k scoped outline',
    '12k nested filters', '12k filtered text', '12k filtered blocks', '12k styled ordinal', '12k last styled'
)
if ($richWorkloads -match $Filter) {
    $sheet = @'
\begin_layout Standard
\family sans
\lang english
\size large
\series bold
\shape italic
\emph on
\color blue
Important
\begin_inset Foot
status collapsed

\begin_layout Plain Layout
\change_deleted 2 1712710231
Removed
\change_unchanged
Detail
\end_layout

\end_inset
\emph default
Body
\end_layout
'@
    $group = (($sheet + [char]10) * 999) + $sheet.Replace('Detail', 'Detail Remark') + [char]10
    Set-Content -LiteralPath $rich -Encoding utf8NoBOM -Value $sample.Replace($body, ($group * 12))
    if ('12k private preview pipe' -match $Filter -or '12k private note search' -match $Filter -or '12k private note audit' -match $Filter) {
        $notes = $group.Replace('\begin_inset Foot', '\begin_inset Note Note') * 12
        Set-Content -LiteralPath $private -Encoding utf8NoBOM -Value $sample.Replace($body, $notes)
    }
}
$dense = Join-Path $dir 'dense.lyx'
$manyLines = Join-Path $dir 'lines.lyx'
if ('400k untracked hits' -match $Filter -or ($LargeReads -and '400k paragraph matches' -match $Filter)) {
    $text = "old " * 400000
    $paragraph = "\begin_layout Standard`n$text`n\end_layout`n"
    Set-Content -LiteralPath $dense -Encoding utf8NoBOM -Value $sample.Replace($body, $paragraph)
}
if ('120k wrapped lines' -match $Filter -or '120k wrapped undo' -match $Filter -or '120k wrapped count' -match $Filter -or
    '120k wrapped phrase' -match $Filter -or ($LargeReads -and ('120k wrapped search','120k wrapped matches' -match $Filter))) {
    $text = "Each line in this styled paragraph has words. `n" * 120000
    $paragraph = "\begin_layout Standard`n\emph on`n${text}once`n\end_layout`n"
    Set-Content -LiteralPath $manyLines -Encoding utf8NoBOM -Value $sample.Replace($body, $paragraph)
}
# In a pasted revision Preview should emit the text once and keep only
# the short label that accompanies it in the Changes list.
$revision = Join-Path $dir 'revision.lyx'
if ('6MiB pasted revision' -match $Filter -or '6MiB pasted revision pipe' -match $Filter -or
    '6MiB regex sparse' -match $Filter -or '6MiB regex phrases' -match $Filter -or ($LargeReads -and '6MiB repeated matches' -match $Filter)) {
    $paste = "An edited paragraph in a draft. " * 196608
    $inputBody = "\begin_layout Standard`n\change_inserted 2 123`n$paste`n\change_unchanged`n\end_layout`n"
    Set-Content -LiteralPath $revision -Encoding utf8NoBOM -Value $sample.Replace($body, $inputBody)
}
# Every change has a different timestamp. Read filters only need the
# regions, whereas a write must retain original authors and timestamps.
$dated = Join-Path $dir 'dated.lyx'
if ($LargeReports -or '40k dated changes' -match $Filter -or '40k dated undo' -match $Filter -or '40k dated edit' -match $Filter -or
    '40k dated deletion' -match $Filter -or '40k replace paragraph' -match $Filter -or
    '40k change lists' -match $Filter -or '40k change pick' -match $Filter -or '40k change preview pipe' -match $Filter) {
    $datedRuns = foreach ($i in 1..40000) {
        "\change_inserted 2 $(1712710231 + $i)`nold`n\change_unchanged`n.`n"
    }
    $content = "\begin_layout Standard`n$($datedRuns -join '')\end_layout`n"
    Set-Content -LiteralPath $dated -Encoding utf8NoBOM -Value $sample.Replace($body, $content)
}
$review = Join-Path $dir 'review.lyx'
$pending = "\begin_layout Standard`n" + ("\change_inserted 2 123`nold`n\change_unchanged`n.`n" * 800) + "\end_layout`n"
Set-Content -LiteralPath $review -Encoding utf8NoBOM -Value $sample.Replace($body, $pending)
# The first row is permanent, the following rows belong to the reviewer.
$table = Join-Path $dir 'table.lyx'
$cell = "<cell alignment=`"left`">`n\begin_inset Text`n`n\begin_layout Plain Layout`nitem`n\end_layout`n\end_inset`n</cell>`n"
$row = ($cell * 3) + "</row>`n"
$grid = "\begin_layout Standard`n\begin_inset Tabular`n<lyxtabular version=`"3`" rows=`"401`" columns=`"3`">`n<features>`n" +
    ("<column alignment=`"left`">`n" * 3) + "<row>`n$row" + ("<row change=`"inserted 1 123`">`n$row" * 400) +
    "</lyxtabular>`n\end_inset`n\end_layout`n"
$marked = $sample.Replace($body, $grid).Replace('\end_header', "\author 1 `"lq user`"`n\end_header")
Set-Content -LiteralPath $table -Encoding utf8NoBOM -Value $marked
# Two complete neighboring rules form a double line. A cell should not
# have to recheck the entire row to determine its own edges.
$wideTable = Join-Path $dir 'wide-table.lyx'
$tallTable = Join-Path $dir 'tall-table.lyx'
function Write-RuledTable($path, $rows, $cols) {
    $attrs = 'alignment="left" valignment="top" topline="true" bottomline="true" leftline="true" rightline="true" usebox="none"'
    $ruled = $cell.Replace('alignment="left"', $attrs)
    $xml = "\begin_layout Standard`n\begin_inset Tabular`n<lyxtabular version=`"3`" rows=`"$rows`" columns=`"$cols`">`n<features>`n" +
        ("<column alignment=`"left`">`n" * $cols) + (("<row>`n" + ($ruled * $cols) + "</row>`n") * $rows) +
        "</lyxtabular>`n\end_inset`n\end_layout`n"
    Set-Content -LiteralPath $path -Encoding utf8NoBOM -Value $sample.Replace($body, $xml)
}
if ('4 x 2048 table' -match $Filter) { Write-RuledTable $wideTable 4 2048 }
if ('1024 x 8 table' -match $Filter -or '8k cells read' -match $Filter -or '8k cells patch' -match $Filter) {
    Write-RuledTable $tallTable 1024 8
}
# Many top-level paragraphs and other grids, but only one table inside
# a matching paragraph. Both pickers must select the same last grid.
$manyGrids = Join-Path $dir 'many-grids.lyx'
$tiny = "\begin_layout Standard`n\begin_inset Tabular`n<lyxtabular version=`"3`" rows=`"1`" columns=`"1`">`n<features>`n" +
    "<column alignment=`"left`">`n<row>`n$cell</row>`n</lyxtabular>`n\end_inset`n\end_layout`n"
if ('2k grids by host' -match $Filter -or '2k grids by position' -match $Filter) {
    $mixed = ($tiny.Replace('layout Standard','layout Quotation') * 1999) + $body + $tiny
    Set-Content -LiteralPath $manyGrids -Encoding utf8NoBOM -Value $sample.Replace($body, $mixed)
}
# A rich cell can have many inline runs with and without equal formulas.
# Edit the surrounding prose without losing the original insets.
$formulaCell = Join-Path $dir 'formula-cell.lyx'
$formulaPatch = Join-Path $dir 'formula-cell.json'
$repeatCell = Join-Path $dir 'repeat-cell.lyx'
$repeatPatch = Join-Path $dir 'repeat-cell.json'
function Write-FormulaCell($source, $patch, $distinct) {
    $formulas = foreach ($i in 1..2000) {
        if ($distinct) { '$x_{' + $i + '}$' } else { '$x$' }
    }
    $insets = foreach ($value in $formulas) { "\begin_inset Formula $value`n\end_inset" }
    $xml = $tiny.Replace('item', ($insets -join "`n"))
    Set-Content -LiteralPath $source -Encoding utf8NoBOM -Value $sample.Replace($body, $xml)
    $runs = @('Notation ') + @(foreach ($value in $formulas) { @{ formula = $value } })
    $json = ConvertTo-Json -InputObject @{ '1,1' = $runs } -Depth 5 -Compress
    Set-Content -LiteralPath $patch -Encoding utf8NoBOM -Value $json
}
if ('2k cell formulas read' -match $Filter -or '2k cell formulas patch' -match $Filter) {
    Write-FormulaCell $formulaCell $formulaPatch $true
}
if ('2k cell repeats patch' -match $Filter) {
    Write-FormulaCell $repeatCell $repeatPatch $false
}
# Status insets such as footnotes are omitted from the editable run list.
# Insert prose at the beginning and map each note to its unchanged suffix.
$noteCell = Join-Path $dir 'note-cell.lyx'
$notePatch = Join-Path $dir 'note-cell.json'
if ('2k cell notes patch' -match $Filter) {
    $note = "\begin_inset Foot`nstatus collapsed`n\begin_layout Plain Layout`nNote`n\end_layout`n\end_inset`n"
    $xml = $tiny.Replace('item', ("abc`n$note" * 2000) + 'end')
    Set-Content -LiteralPath $noteCell -Encoding utf8NoBOM -Value $sample.Replace($body, $xml)
    $json = ConvertTo-Json -InputObject @{ '1,1' = 'added ' + ('abc' * 2000) + 'end' }
    Set-Content -LiteralPath $notePatch -Encoding utf8NoBOM -Value $json
}
$symbolCell = Join-Path $dir 'symbol-cell.lyx'
if ('4k cell symbols' -match $Filter) {
    $fragment = "nested\SpecialChar ldots`n\SpecialChar ldots`n"
    $xml = $tiny.Replace('item', $fragment * 2000)
    Set-Content -LiteralPath $symbolCell -Encoding utf8NoBOM -Value $sample.Replace($body, $xml)
}
$anchors = Join-Path $dir 'anchors.lyx'
if ($LargeReports -or '8k shared heading labels' -match $Filter -or '8k label counts' -match $Filter -or '8k label audit' -match $Filter) {
    # Exercise shared nameref metadata. Each label needs the same heading
    # title even if the file contains only a few actual name references.
    $labels = [Text.StringBuilder]::new()
    $null = $labels.AppendLine('\begin_layout Section')
    $null = $labels.AppendLine('Long heading with formatting and symbols. ' * 200)
    $null = $labels.AppendLine('\end_layout')
    for ($i = 0; $i -lt 8000; $i++) {
        $null = $labels.AppendLine(@"
\begin_layout Standard
Item $i
\begin_inset CommandInset label
LatexCommand label
name "sample:$i"
\end_inset
\end_layout
"@)
    }
    $null = $labels.AppendLine(@'
\begin_layout Standard
\begin_inset CommandInset ref
LatexCommand nameref
reference "sample:10"
\end_inset
\end_layout
'@)
    Set-Content -LiteralPath $anchors -Encoding utf8NoBOM -Value $sample.Replace($body, $labels.ToString())
}
# TeX commands inside a single ERT need byte offsets mapped back to
# LyX source lines. Distinguish many small commands from a large paste.
$ert = Join-Path $dir 'references-in-ert.lyx'
$paste = Join-Path $dir 'pasted-ert.lyx'
if ('20k ERT references' -match $Filter -or '6MiB ERT paste' -match $Filter) {
    $tex = "\begin_layout Standard`n\begin_inset ERT`nstatus open`n\begin_layout Plain Layout`n"
    $end = "\end_layout`n\end_inset`n\end_layout`n"
    $refs = "Some text. `n\backslash`nref{sec:missing}`n" * 20000
    Set-Content -LiteralPath $ert -Encoding utf8NoBOM -Value $sample.Replace($body, "$tex$refs$end")
    $comment = '% ' + ('0' * (6MB)) + "`n"
    Set-Content -LiteralPath $paste -Encoding utf8NoBOM -Value $sample.Replace($body, "$tex$comment$end")
}
$index = Join-Path $dir 'index.lyx'
if ('12k index entries' -match $Filter) {
    # Mostly distinct entries, with repeated terms needing several links.
    $terms = [Text.StringBuilder]::new()
    for ($i = 0; $i -lt 12000; $i++) {
        $term = ($i * 137) % 10000
        $null = $terms.AppendLine(@"
\begin_layout Standard
Paragraph $i
\begin_inset Index idx
range none
pageformat default
status collapsed

\begin_layout Plain Layout
Term $term
\end_layout
\end_inset
\end_layout
"@)
    }
    $null = $terms.AppendLine(@'
\begin_layout Standard
\begin_inset CommandInset index_print
LatexCommand printindex
type "idx"
\end_inset
\end_layout
'@)
    Set-Content -LiteralPath $index -Encoding utf8NoBOM -Value $sample.Replace($body, $terms.ToString())
}
$referencesDoc = Join-Path $dir 'references.lyx'
$reference = "See`n\begin_inset CommandInset ref`nLatexCommand ref`nreference `"sec:missing`"`n\end_inset`n"
$series = "\begin_layout Standard`n" + ($reference * 2000) + "\end_layout`n"
Set-Content -LiteralPath $referencesDoc -Encoding utf8NoBOM -Value $sample.Replace($body, $series)
# A reference audit needs keys and parse coverage, while bib needs entries.
$paper = Join-Path $dir 'paper.lyx'
$bibliography = Join-Path $dir 'bibliography.lyx'
if ('20k bibliography path' -match $Filter -or ($LargeReads -and '64MiB bibliography path' -match $Filter)) {
    $bibBlock = @"
\begin_layout Standard
\begin_inset CommandInset bibtex
LatexCommand bibtex
bibfiles "library"
\end_inset
\end_layout
"@
    Set-Content -LiteralPath $bibliography -Encoding utf8NoBOM -Value $sample.Replace($body, "$body$bibBlock`n")
    Set-Content -LiteralPath (Join-Path $dir 'library.bib') -Encoding utf8NoBOM -Value '@book{intro, title={Introduction}}'
}
$bib = Join-Path $dir 'refs.bib'
if ('10k bib audit' -match $Filter -or '10k bib read' -match $Filter -or '10k bib search' -match $Filter -or '10k bib preview' -match $Filter) {
    $references = [Text.StringBuilder]::new()
    $abstract = 'An ordinary paragraph of prose about this paper. ' * 10
    foreach ($i in 1..10000) {
        $null = $references.AppendLine("@article{key$i, title={Paper $i}, author={Moreau, François and Chan, Leo}, year={2026}, journal={A journal}, volume={12}, pages={1--8}, doi={10.1234/$i}, abstract={$abstract}}")
    }
    Set-Content -LiteralPath $bib -Encoding utf8NoBOM -Value $references.ToString()
    $citations = @"
\begin_layout Standard
\begin_inset CommandInset citation
LatexCommand cite
key "key123,key8678,missing"
\end_inset
\begin_inset CommandInset bibtex
LatexCommand bibtex
btprint "btPrintCited"
bibfiles "refs"
\end_inset
\end_layout

"@
    Set-Content -LiteralPath $paper -Encoding utf8NoBOM -Value $sample.Replace($body, $citations)
}
# A warm vector-image cache hit must validate the source and reuse its PNG.
$graphic = Join-Path $dir 'graphic.lyx'
if ('96MiB cached graphic' -match $Filter) {
    $source = Join-Path $dir 'large.eps'
    $writer = [IO.File]::Create($source)
    try { $writer.SetLength(96MB) } finally { $writer.Dispose() }
    $hash = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash.ToLowerInvariant()
    foreach ($cwd in $workspaces.Values) {
        $cache = New-Item -ItemType Directory -Path "$cwd/.lq/cache/raster" -Force
        Copy-Item -LiteralPath "$root/tests/fixtures/Synthetic/live-figure.png" -Destination "$cache/$hash-d120-p0c.png"
    }
    $figure = "\begin_layout Standard`n\begin_inset Graphics`n`tfilename large.eps`n\end_inset`n\end_layout`n"
    Set-Content -LiteralPath $graphic -Encoding utf8NoBOM -Value $sample.Replace($body, $figure)
}
# A distinct name for every branch stresses grouping in the edit summary.
$namedBranches = Join-Path $dir 'branches.lyx'
if ('12k named branches' -match $Filter) {
    $blocks = [Text.StringBuilder]::new()
    for ($n=1; $n -le 12000; $n++) {
        $null = $blocks.Append("\begin_layout Standard`n\begin_inset Branch Variant$n`nstatus open`n`n")
        $null = $blocks.Append("\begin_layout Plain Layout`nword`n\end_layout`n\end_inset`n\end_layout`n")
    }
    Set-Content -LiteralPath $namedBranches -Encoding utf8NoBOM -Value $sample.Replace($body, $blocks.ToString())
}
$edit = Join-Path $dir 'edit.lyx'
$replace = 'set', $edit, 'layout[Standard]', 'revised', '--find', 'repeated'
foreach ($cwd in $workspaces.Values) {
    if ('1k other snapshots' -notmatch $Filter) { continue }
    $busy = Join-Path $cwd 'shared-state'
    $smallEdit = Join-Path $busy 'doc.lyx'
    $history = New-Item -ItemType Directory -Path "$busy/.lq/undo" -Force
    Set-Content -LiteralPath "$busy/.lq/config.json" -Value '{"refresh":"none","trackChanges":false}' -Encoding utf8NoBOM
    $template = $sample.Replace($body,"\begin_layout Standard`nOther {n}`n\end_layout`n")
    [IO.File]::WriteAllText($smallEdit,$template.Replace('Other {n}', 'First'))
    for ($i=1; $i -le 1000; $i++) {
        $other = Join-Path $busy "doc-$i.lyx"
        $content = $template.Replace('{n}',$i.ToString())
        [IO.File]::WriteAllText($other,$content)
        $digest = [Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($content))
        $name = [Convert]::ToHexString($digest).ToLowerInvariant()
        $stored = [ordered]@{ filePath=$other; entries=@() }
        [IO.File]::WriteAllText("$history/$name.json", (ConvertTo-Json -Compress $stored))
    }
}
$cases = [ordered]@{
    '1k other snapshots' = 'set', 'doc.lyx', 'layout', 'Second'
    'guide dump shallow' = 'dump', $guide, '--depth', '2'
    'guide dump full' = 'dump', $guide
    'guide read' = 'read', $guide, 'layout[Standard]'
    'guide count' = 'read', $guide, 'layout[Standard]', '--count'
    'guide prose' = 'read', $guide, 'layout', '--text-only'
    'guide siblings' = 'read', $guide, 'layout ~ layout[Standard]:last', '--count'
    'guide find count' = 'find', $guide, 'the', '--count'
    'guide find' = 'find', $guide, 'the'
    'guide outline' = 'outline', $guide
    '8k shared heading labels' = 'preview', $anchors
    '8k label counts' = 'outline', $anchors, '--lists'
    '8k label audit' = 'outline', $anchors, 'brokenrefs'
    '12k index entries' = 'preview', $index
    '2k reference excerpts' = 'outline', $referencesDoc, 'brokenrefs'
    'guide audit' = 'outline', $guide, 'brokenrefs'
    'guide preview' = 'preview', $guide
    'math manual' = 'preview', (Join-Path $root 'tests/fixtures/Help/Math.lyx')
    '9k inline formulas' = 'preview', $notation
    '3k aligned rows' = 'preview', $rows
    '192k math atoms' = 'preview', $longSum
    '64k matrix cells' = 'preview', $matrix
    '8k unsupported insets' = 'preview', $unknown
    '20k ERT references' = 'outline', $ert, '--lists'
    '6MiB ERT paste' = 'outline', $paste, '--lists'
    '3k equation lists' = 'outline', $rows, '--lists'
    '3k equation pick' = 'outline', $rows, 'equation', '--nth', '2000'
    '96MiB cached graphic' = 'preview', $graphic
    '10k bib audit' = 'outline', $paper, 'brokenrefs'
    '10k bib preview' = 'preview', $paper
    '20k bibliography path' = 'bib', $bibliography
    '10k bib read' = 'bib', $bib
    '10k bib search' = 'bib', $bib, '--search', 'key8678'
    '20k dump shallow' = 'dump', $large, '--depth', '2'
    '12k text count' = 'read', $rich, 'text', '--count'
    '12k raw text' = 'read', $rich, 'text'
    '12k styled notes' = 'read', $rich, 'text:property(emph):property(family=sans):change(current)', '--count'
    '12k filtered text' = 'read', $rich, 'text:property(emph):property(family=sans):change(current)'
    '12k styled ordinal' = 'read', $rich, 'text:property(emph):property(family=sans):change(current):nth-match(7n+3)', '--count'
    '12k last styled' = 'read', $rich, 'layout:property(emph):nth-match(odd):last', '--text-only'
    '12k filtered blocks' = 'read', $rich, 'layout[Standard]:property(lang=french), inset[Foot]:change(deleted)', '--text-only'
    '120k wrapped phrase' = 'read', $manyLines, 'layout:contains("words. once")', '--count'
    '12k nested filters' = 'read', $rich, 'layout[Standard]:not(inset[Note]):not(text:property(lang=french)):not(:contains("Unknown"))', '--count'
    '40k change lists' = 'outline', $dated, '--lists'
    '40k change pick' = 'outline', $dated, 'change', '--nth', '20000'
    '20k numbered layouts' = 'outline', $counterFile, '--lists'
    '20k numbered audit' = 'outline', $counterFile, 'brokenrefs'
    'guide lists' = 'outline', $guide, '--lists'
    '40k dated changes' = 'read', $dated, 'text:change(inserted)', '--count'
    '40k dated edit' = 'set', $edit, 'text:change(inserted):last', 'new'
    '40k dated deletion' = 'delete', $edit, 'text:change(inserted):last'
    '40k replace paragraph' = 'set', $edit, 'layout[Standard]', 'new', '--replace-all'
    '16 nested exclusions' = 'read', $nestedText, 'layout:not(:contains("missing"))', '--count'
    '20k exclusions' = 'read', $large, 'layout:not(inset[Foot]):not(layout[Section]):not(:contains("missing"))', '--count'
    '20k last' = 'read', $large, 'layout:last'
    '20k ordinal union' = 'read', $large, 'layout:nth-match(101n+1), layout:nth-match(-n+10), layout:last', '--count'
    '20k count' = 'read', $large, 'layout[Standard]', '--count'
    '20k read' = 'read', $large, 'layout'
    '20k prose' = 'read', $large, 'layout', '--text-only'
    '16 nested find' = 'find', $nestedText, 'missing'
    '16 nested count' = 'find', $nestedText, 'missing', '--count'
    '12k note find' = 'find', $rich, 'Removed'
    '12k note hits' = 'find', $rich, 'Detail'
    '12k footnote preview pipe' = 'preview', $rich
    '12k private preview pipe' = 'preview', $private
    '12k private note search' = 'find', $private, 'Remark', '--scope', 'inset[Note Note] layout'
    '12k scoped search' = 'find', $rich, 'Remark', '--scope', 'layout[Standard]'
    '12k scoped count' = 'find', $rich, 'Detail', '--scope', 'body inset[Foot] layout', '--count'
    '12k scoped filter' = 'find', $rich, 'Detail', '--scope', 'layout:property(emph), inset[Foot] layout', '--count'
    '12k scoped outline' = 'outline', $rich, '--lists', '--scope', 'layout, inset[Foot] layout'
    '12k private note audit' = 'outline', $private, 'brokenrefs'
    '12k note sparse' = 'find', $rich, 'Remark', '--word'
    '12k note count' = 'find', $rich, 'Detail', '--count'
    '120k wrapped count' = 'find', $manyLines, 'once', '--count'
    '20k find' = 'find', $large, 'repeated'
    '20k regex find' = 'find', $large, '--regex', '(\p{L}+)\s+(word|text)\b'
    '6MiB regex sparse' = 'find', $revision, '--regex', '--count', 'references?\s+\d+'
    '6MiB regex phrases' = 'find', $revision, '--regex', '--count', '(edited|missing) (reference|word)'
    '20k regex literal' = 'find', $large, '--regex', '--count', 'repeated'
    '20k regex captures' = 'find', $large, '--regex', '--count', '(\p{L}+)\s+(word|text)\b'
    '20k regex alternatives' = 'find', $large, '--regex', '--count', 'table|figure|no-match|repeated|new|example|note|theorem'
    '20k folded literal' = 'find', $large, '--ignore-case', '--count', 'REPEATED'
    '3k sibling chain' = 'read', $lists, 'layout[Itemize] ~ layout[Standard] ~ layout:last', '--count'
    '300 sparse chain' = 'read', $chain, 'layout ~ layout ~ layout:nth-match(300n+1)', '--count'
    '300 chained stride' = 'read', $chain, 'layout ~ layout ~ layout:nth-match(odd):last', '--count'
    '300 sibling ordinal' = 'read', $chain, 'layout ~ layout ~ layout:nth-match(5)', '--count'
    '4 x 2048 table' = 'preview', $wideTable
    '1024 x 8 table' = 'preview', $tallTable
    '3k list breaks' = 'preview', $lists
    '20k list items' = 'preview', $enumeration
    '16 nested list breaks' = 'preview', $nested
    '20 boxes preview pipe' = 'preview', $deepDelete
    '4k preamble paragraphs' = 'preview', $preamble
    '3k insert after' = 'insert', $edit, 'layout[Standard]', 'after', '--layout', 'Standard', '--text', 'Inserted'
    '400k untracked hits' = 'set', $edit, 'layout', 'fresh', '--find', 'old'
    '120k wrapped lines' = 'set', $edit, 'layout:property(emph)', 'twice', '--find', 'once'
    '12k styled replace' = 'set', $edit, 'layout:property(emph)', 'new', '--find', 'old'
    '12k direct text' = 'set', $edit, 'layout text:property(emph)', 'new'
    '2k grids by host' = 'table', $manyGrids, 'layout[Standard]'
    '2k grids by position' = 'table', $manyGrids, '--nth', '2000'
    '8k cells read' = 'table', $tallTable
    '8k cells patch' = 'table', $edit, 'set', '--data', '{"900,5":"changed"}'
    '2k cell formulas read' = 'table', $formulaCell
    '2k cell formulas patch' = 'table', $edit, 'set', '--data-file', $formulaPatch
    '2k cell repeats patch' = 'table', $edit, 'set', '--data-file', $repeatPatch
    '2k cell notes patch' = 'table', $edit, 'set', '--data-file', $notePatch
    '4k cell symbols' = 'table', $symbolCell
    '400 table rows replay' = 'undo', $edit, 'inset[Tabular]'
    '800 pending text' = 'set', $edit, 'layout text:change(inserted)', 'new'
    '800 mixed find' = 'set', $edit, 'layout text', 'changed', '--find', '.'
    '800 mixed set' = 'set', $edit, 'layout text', 'changed'
    '20k insert one' = 'insert', $edit, 'layout:last', 'after', '--layout', 'Standard', '--text', 'Inserted'
    '20k delete one' = 'delete', $edit, 'layout[Standard]:first'
    '20 untracked boxes' = 'delete', $edit, 'layout'
    '20 untracked boxes undo' = 'undo', $edit
    '20k untracked delete' = 'delete', $edit, 'layout[Standard]:last'
    '20k sparse replace' = 'set', $edit, 'layout[Standard]', 'revised', '--find', 'specific'
    '20k sparse undo' = 'undo', $edit
    '20k tracked replace' = $replace
    '12k named branches' = 'set', $edit, 'inset[Branch]', 'revised', '--find', 'word'
    '20k undo' = 'undo', $edit
    '20k insert undo' = 'undo', $edit
    '120k wrapped undo' = 'undo', $edit
    '40k dated undo' = 'undo', $edit
    '80 includes preview' = 'preview', $master
    '80 includes audit' = 'outline', $master, 'brokenrefs'
    '24k formatted runs' = 'preview', $styled
    '6MiB pasted revision' = 'preview', $revision
    '6MiB pasted revision pipe' = 'preview', $revision
    '20k preview' = 'preview', $large
    '20k preview pipe' = 'preview', $large
    '40k change preview pipe' = 'preview', $dated
    'guide odd last' = 'read', $guide, 'layout ~ layout:nth-match(odd):last', '--count'
    'guide section ranges' = 'read', $guide, 'layout[Section] ~ layout:until(layout[Section]):nth-match(3n+1):last', '--count'
    'guide positional' = 'read', $guide, 'layout ~ layout:nth-match(5)', '--count'
}
# These workloads exercise the installed LyX template engine. Fail if a
# machine only has the simpler author-year fallback.
if ($InstalledLyX -and ('3k citations' -match $Filter -or '500 citation keys' -match $Filter)) {
    $single = Join-Path $dir 'citations.lyx'
    $many = Join-Path $dir 'many-keys.lyx'
    $one = "\begin_inset CommandInset citation`nLatexCommand cite`nkey `"ref0`"`n\end_inset`n"
    $keys = @(0..499 | ForEach-Object { "ref$($_ % 140)" })
    $long = $one.Replace('ref0', ($keys -join ','))
    $doc = $sample.Replace('\end_header', "\cite_engine basic`n\end_header")
    $paragraph = "\begin_layout Standard`n$($one * 3000)\end_layout`n"
    Set-Content -LiteralPath $single -Encoding utf8NoBOM -Value $doc.Replace($body, $paragraph)
    Set-Content -LiteralPath $many -Encoding utf8NoBOM -Value $doc.Replace($body, "\begin_layout Standard`n$($long)\end_layout`n")
    foreach ($exe in $executables) {
        $preview = & $exe.FullName preview $many | ConvertFrom-Json
        if (!$preview.html.Contains(">$('[#' + ($keys -join ', #') + ']')</a>")) {
            throw 'Expected all keys rendered with the installed basic.citeengine'
        }
    }
    $cases['3k citations'] = 'preview', $single
    $cases['500 citation keys'] = 'preview', $many
}
# Exercise the lazy icon table only on machines with a LyX installation.
if ('1k toolbar icons' -match $Filter -and $InstalledLyX) {
    $icons = Join-Path $dir 'icons.lyx'
    $button = "\begin_inset Info`ntype `"icon`"`narg `"dialog-toggle toc`"`n\end_inset`n"
    $paragraph = "\begin_layout Standard`n$($button * 1000)\end_layout`n"
    Set-Content -LiteralPath $icons -Encoding utf8NoBOM -Value $sample.Replace($body, $paragraph)
    $cases['1k toolbar icons'] = 'preview', $icons
    $cases['1k toolbar icons pipe'] = 'preview', $icons
}
# The original CLI did not reserve a stack for deeply nested documents.
if ($DeepPreview) {
    $cases['80 boxes preview'] = 'preview', $boxedText
    $cases['80 boxes preview pipe'] = 'preview', $boxedText
    # The innermost prose should not be decoded once per ancestor on undo.
    $cases['80 untracked boxes undo'] = 'undo', $edit
    # Isolate script handling from general expression length. Consecutive
    # scripts expose repeated copying of a growing MathML subtree.
    $expressions = [ordered]@{
        '16k primes' = 'f' + ("'" * 16000)
        '16k chemical scripts' = '\ce{H' + ('^{2}_{3}' * 8000) + '}'
        '24k scripted terms' = ('x_{2}^3+' * 24000) + '0'
    }
    foreach ($entry in $expressions.GetEnumerator()) {
        $file = Join-Path $dir ($entry.Key + '.lyx')
        $display = "\begin_layout Standard`n\begin_inset Formula \[$($entry.Value)\]`n\end_inset`n\end_layout`n"
        Set-Content -LiteralPath $file -Encoding utf8NoBOM -Value $sample.Replace($body, $display)
        $cases[$entry.Key] = 'preview', $file
    }
}
# Full reports should not need to retain an extra copy of every result.
# One heading can supply thousands of labels, and one label can own
# references from thousands of different paragraphs.
if ($LargeReports) {
    $report = Join-Path $dir 'report.lyx'
    $definition = @'
\begin_layout Standard
\begin_inset CommandInset label
LatexCommand label
name "sec:present"
\end_inset
\end_layout
'@
    $references = "\begin_layout Standard`n" + ($reference * 3) + "This is the next sentence.`n\end_layout`n"
    $content = $definition + "`n" + ($references.Replace('sec:missing', 'sec:present') * 6000)
    Set-Content -LiteralPath $report -Encoding utf8NoBOM -Value $sample.Replace($body, $content)
    $missing = Join-Path $dir 'missing.lyx'
    Set-Content -LiteralPath $missing -Encoding utf8NoBOM -Value $sample.Replace($body, $references * 6000)
    # An excerpt needs its neighboring words, even when the paragraph
    # on either side is much longer than the 200-character result.
    $context = Join-Path $dir 'context.lyx'
    $words = 'the surrounding words. ' * 150000
    $paragraph = "\begin_layout Standard`n$words`n$reference$words`n\end_layout`n"
    Set-Content -LiteralPath $context -Encoding utf8NoBOM -Value $sample.Replace($body, $paragraph)
    $headings = Join-Path $dir 'headings.lyx'
    $section = "\begin_layout Section`nA section`n\end_layout`n"
    $sub = "\begin_layout Subsection`nA subsection`n\end_layout`n"
    Set-Content -LiteralPath $headings -Encoding utf8NoBOM -Value $sample.Replace($body, ($section + $sub * 9) * 2000)
    $cases['guide label report'] = 'outline', $guide, 'label'
    $cases['8k label report'] = 'outline', $anchors, 'label'
    $cases['8k label match'] = 'outline', $anchors, 'label', '--filter', 'sample:5678'
    $cases['18k grouped references'] = 'outline', $report, 'label'
    $cases['18k missing references'] = 'outline', $missing, 'label'
    $cases['6MiB reference context'] = 'outline', $context, 'brokenrefs'
    $cases['18k missing audit'] = 'outline', $missing, 'brokenrefs'
    $cases['18k reference pick'] = 'outline', $report, 'label', '--nth', '1400'
    # A saved paragraph can have many changes by the same author, each
    # with its own timestamp and the same closing marker.
    $adjacent = Join-Path $dir 'adjacent.lyx'
    $changes = foreach ($i in 1..6000) {
        "\change_inserted 2 $(1712710231 + $i)`nword$i`n"
    }
    $content = "\begin_layout Standard`n$($changes -join '')\change_unchanged`n\end_layout`n"
    Set-Content -LiteralPath $adjacent -Encoding utf8NoBOM -Value $sample.Replace($body, $content)
    $cases['6k adjacent changes'] = 'outline', $adjacent, 'change'
    $cases['40k change report'] = 'outline', $dated, 'change'
    $cases['40k change filter'] = 'outline', $dated, 'change', '--filter', 'absent'
    $cases['20k headings'] = 'outline', $headings
    $cases['20k headings filter'] = 'outline', $headings, '--filter', 'absent'
}
# A million syntax nodes. Keep this optional for builds that allocate a
# full document and traversal state even when asked for just one match.
if ($LargeReads -or $LargeEdits) {
    $million = Join-Path $dir 'million.lyx'
    $proseFile = Join-Path $dir 'book.lyx'
    # Long paragraphs are split across physical lines by the LyX writer.
    $line = ("A paragraph with ordinary prose. " * 2) + "`n"
    $section = "\begin_layout Standard`n\emph on`n" + ($line * 15) + "\emph default`n\end_layout`n"
    $stream = [IO.StreamWriter]::new($proseFile,$false,[Text.UTF8Encoding]::new($false))
    try {
        $stream.Write($sample.Substring(0,$sample.IndexOf($body)))
        $batch = $section * 1024
        $withHit = $batch.Remove(0, $section.Length).Insert(0, $section.Replace('ordinary', 'distinct'))
        for ($i=0; $i -lt 64; $i++) {
            if ($i % 8 -eq 4) { $stream.Write($withHit) } else { $stream.Write($batch) }
        }
        $stream.Write($sample.Substring($sample.IndexOf($body)+$body.Length))
    } finally { $stream.Dispose() }
    $millionParagraph = "\begin_layout Standard`nA`n\emph on`nstyled`n\emph default`ndone`n\series bold`nend`n\end_layout`n"
    Set-Content -LiteralPath $million -Encoding utf8NoBOM -Value $sample.Replace($body, $millionParagraph * 125000)
}
if ($LargeEdits) {
    $cases['64MiB set paragraph'] = 'set', $edit, 'layout[Standard]:nth-match(32768)', 'Revised'
    $cases['64MiB set undo'] = 'undo', $edit
    $cases['64MiB find replace'] = 'set', $edit, 'layout:last', 'revised', '--find', 'ordinary'
    $cases['64MiB insert'] = 'insert', $edit, 'layout:last', 'after', '--layout', 'Standard', '--text', 'Added'
    $cases['64MiB insert undo'] = 'undo', $edit
    $cases['64MiB distant inserts'] = 'insert', $edit, 'layout:last, layout:first', 'after', '--layout', 'Standard', '--text', 'Added'
    $cases['64MiB distant undo'] = 'undo', $edit
    $cases['64MiB delete'] = 'delete', $edit, 'layout:first'
    $cases['1M styled set'] = 'set', $edit, 'layout:property(emph):last', 'Revised'
    $cases['1M descendant set'] = 'set', $edit, 'layout text:property(emph):last', 'Revised'
    $cases['1M descendant opening'] = 'set', $edit, 'layout text:first', 'Revised'
    $cases['1M descendant closing'] = 'set', $edit, 'layout text:last', 'Revised'
    $cases['1M descendant chain'] = 'set', $edit, 'body layout text:last', 'Revised'
}
if ($LargeReads) {
    if ('64MiB bibliography path' -match $Filter) {
        $bookWithBib = Join-Path $dir 'book-bib.lyx'
        $stream = [IO.StreamWriter]::new($bookWithBib,$false,[Text.UTF8Encoding]::new($false))
        try {
            $stream.Write($sample.Substring(0,$sample.IndexOf($body)))
            for ($i=0; $i -lt 64; $i++) { $stream.Write($batch) }
            $stream.WriteLine($bibBlock)
            $stream.Write($sample.Substring($sample.IndexOf($body)+$body.Length))
        } finally { $stream.Dispose() }
        $cases['64MiB bibliography path'] = 'bib', $bookWithBib
    }
    # Distinguish a single very wide row from many input lines and
    # distinguish the cost of retaining all hits from projecting the text.
    $cases['400k paragraph matches'] = 'find', $dense, 'old'
    $cases['120k wrapped search'] = 'find', $manyLines, 'once'
    $cases['120k wrapped matches'] = 'find', $manyLines, 'Each'
    $cases['6MiB repeated matches'] = 'find', $revision, 'a'
    $cases['64MiB all body'] = 'read', $proseFile, 'body'
    $cases['1M mixed order'] = 'read', $million, 'layout, text:property(emph)'
    $cases['1M overlapping text'] = 'read', $million, 'text:property(emph), text, property[emph]'
    $cases['1M mixed excerpts'] = 'read', $million, 'text:property(emph), layout, text:property(emph)', '--text-only'
    $cases['64MiB sparse union'] = 'read', $proseFile, 'layout:contains(distinct), text:nth-match(120000n+1)'
    $cases['1M nested matches'] = 'read', $million, 'layout, property[emph]'
    $cases['64MiB shallow dump'] = 'dump', $proseFile, '--depth', '2'
    $cases['64MiB full dump'] = 'dump', $proseFile
    $cases['64MiB all paragraphs'] = 'read', $proseFile, 'layout[Standard]'
    $cases['64MiB body prose'] = 'read', $proseFile, 'body', '--text-only'
    $cases['64MiB all prose'] = 'read', $proseFile, 'layout[Standard]', '--text-only'
    $cases['64MiB rare paragraphs'] = 'read', $proseFile, 'layout:contains(distinct)'
    $cases['64MiB rare prose'] = 'read', $proseFile, 'layout:contains(distinct)', '--text-only'
    $cases['64MiB sparse stride'] = 'read', $proseFile, 'layout:nth-match(8192n+3)'
    $cases['1M raw text'] = 'read', $million, 'text'
    $cases['1M all paragraphs'] = 'read', $million, 'layout'
    $cases['1M all runs'] = 'read', $million, 'text', '--text-only'
    $cases['1M styled prose'] = 'read', $million, 'layout:property(emph)', '--count', '--text-only'
    $cases['64MiB layout count'] = 'read', $proseFile, 'layout[Standard]', '--count'
    $cases['64MiB styled count'] = 'read', $proseFile, 'text:property(emph)', '--count'
    $cases['64MiB layout last'] = 'read', $proseFile, 'layout:last'
    $cases['64MiB early layout'] = 'read', $proseFile, 'layout[Standard]:nth-match(3)'
    $cases['64MiB middle text'] = 'read', $proseFile, 'text:property(emph):nth-match(491521)', '--text-only'
    $cases['64MiB last odd layout'] = 'read', $proseFile, 'layout:property(emph):nth-match(odd):last'
    $cases['64MiB search count'] = 'find', $proseFile, 'missing', '--count'
    $cases['64MiB phrase count'] = 'read', $proseFile, 'layout:contains("prose. A")', '--count'
    $cases['64MiB descendant count'] = 'read', $proseFile, 'layout[Standard] text', '--count'
    $cases['64MiB descendant last'] = 'read', $proseFile, 'layout text:property(emph):last', '--text-only'
    $cases['64MiB scoped count'] = 'find', $proseFile, 'ordinary', '--scope', 'layout[Standard]', '--count'
    $cases['64MiB scoped filter'] = 'find', $proseFile, 'ordinary', '--scope', 'layout:property(emph),layout:contains(distinct)', '--count'
    $cases['64MiB scoped ordinal'] = 'find', $proseFile, 'ordinary', '--scope', 'layout:property(emph):nth-match(8192n+3)', '--count'
    $cases['64MiB scoped rare'] = 'find', $proseFile, 'ordinary', '--scope', 'layout:contains(distinct)'
    $cases['64MiB scoped last'] = 'find', $proseFile, 'ordinary', '--scope', 'layout:property(emph):last'
    $cases['64MiB last count'] = 'find', $proseFile, 'ordinary', '--scope', 'layout:property(emph):nth-match(odd):last', '--count'
    $cases['64MiB scoped miss'] = 'find', $proseFile, 'missing', '--scope', 'body layout[Standard]'
    $cases['64MiB scoped hits'] = 'find', $proseFile, 'distinct', '--scope', 'body layout[Standard]'
    $cases['64MiB sparse search'] = 'find', $proseFile, 'distinct'
    $cases['64MiB dense search'] = 'find', $proseFile, '^A paragraph', '--regex'
    $cases['1M styled count'] = 'read', $million, 'layout:property(emph)', '--count'
    $cases['1M styled last'] = 'read', $million, 'layout:property(emph):last'
    $cases['1M styled stride'] = 'read', $million, 'text:property(emph):nth-match(odd)', '--count'
    $cases['1M structural union'] = 'read', $million, 'layout:first,layout:nth-match(7n+2),layout:last', '--count'
    $cases['1M mixed union'] = 'read', $million, 'layout:first,property:nth-match(135n+2),layout:last', '--count'
    $cases['1M descendant count'] = 'read', $million, 'layout text', '--count'
    $cases['1M descendant property'] = 'read', $million, 'body layout[Standard] text:property(emph)', '--count'
    $cases['1M descendant stride'] = 'read', $million, 'layout[Standard] text:nth-match(odd)', '--count'
    $cases['1M descendant first'] = 'read', $million, 'layout text:property(emph):first', '--text-only'
    $cases['1M descendant last'] = 'read', $million, 'layout text:property(emph):last', '--text-only'
    $cases['1M scoped count'] = 'find', $million, 'styled', '--scope', 'layout[Standard], layout', '--count'
    $cases['1M scoped filter'] = 'find', $million, 'styled', '--scope', 'layout:property(emph),layout:contains(styled)', '--count'
    $cases['1M scoped last'] = 'find', $million, 'styled', '--scope', 'layout:property(emph):last'
    $cases['1M dense search'] = 'find', $million, 'styled'
}
# The original CLI would enumerate nearly 36 billion paths. Only use
# this extra workload with builds that already share sibling ranges.
if ($LongRanges) {
    $cases['6k sparse stride'] = 'read', $lists, 'layout ~ layout:nth-match(700n+1)', '--count'
    $cases['6k chained results'] = 'read', $lists, 'layout ~ layout ~ layout:nth-match(odd)', '--count'
    $cases['6k filtered anchors'] = 'read', $lists, 'layout ~ layout:nth-match(odd) ~ layout:nth-match(3n+1)', '--count'
    $cases['6k chained stride'] = 'read', $lists, 'layout ~ layout ~ layout:nth-match(odd):last', '--count'
}
function Measure-LqProcess($exe, $arguments, [switch] $pipe, $cwd = $workspaces[$exe.FullName]) {
    $process = [Diagnostics.Process]::new()
    try {
        $start = $process.StartInfo
        $start.FileName = $exe.FullName
        $start.WorkingDirectory = $cwd
        $start.UseShellExecute = $false
        $start.CreateNoWindow = $true
        if ($pipe) {
            $start.Environment['LQ_PREVIEW_ASSET_DIR'] = $cwd
            $start.Environment['LQ_PREVIEW_FORMAT'] = 'lyx-preview/columns-1'
            $start.Environment['LQ_PREVIEW_HTML'] = 'raw-1'
            $start.Environment['LQ_PREVIEW_DOM'] = 'owners-1'
        }
        $start.RedirectStandardOutput = $true
        foreach ($arg in $arguments) { $start.ArgumentList.Add($arg) }
        $null = $process.Start()
        $drain = $process.StandardOutput.BaseStream.CopyToAsync([IO.Stream]::Null)
        $peak = 0L
        while (!$process.HasExited) {
            # A 1ms WaitForExit can sleep an entire timer tick on Windows
            # and miss the peak of a short run.
            $null = [Threading.Thread]::Yield()
            $process.Refresh()
            try { $peak = [Math]::Max($peak, $process.PeakWorkingSet64) }
            catch [InvalidOperationException] { break }
        }
        $process.WaitForExit()
        $drain.Wait()
        if ($process.ExitCode) { throw "lq $arguments exited $($process.ExitCode)" }
        [pscustomobject]@{
            MS = ($process.ExitTime - $process.StartTime).TotalMilliseconds
            MiB = $peak / 1MB
        }
    } finally {
        $process.Dispose()
    }
}
function Measure-Workload($exe, $name) {
    if ($name -eq '1k other snapshots') {
        # Each edit starts from the previous successful save.
        $busy = Join-Path $workspaces[$exe.FullName] 'shared-state'
        $smallEdit = Join-Path $busy 'doc.lyx'
        $cases[$name][3] = if ([IO.File]::ReadAllText($smallEdit).Contains('First')) { 'Second' } else { 'First' }
        return Measure-LqProcess $exe $cases[$name] -Cwd $busy
    }
    if ($name -in '64MiB set paragraph','64MiB set undo','64MiB find replace','64MiB insert',
        '64MiB insert undo','64MiB distant inserts','64MiB distant undo','64MiB delete') {
        Copy-Item -LiteralPath $proseFile -Destination $edit
        if ($name -eq '64MiB set undo') { $null = Measure-LqProcess $exe $cases['64MiB set paragraph'] }
        if ($name -eq '64MiB insert undo') { $null = Measure-LqProcess $exe $cases['64MiB insert'] }
        if ($name -eq '64MiB distant undo') { $null = Measure-LqProcess $exe $cases['64MiB distant inserts'] }
    } elseif ($name -in '1M styled set', '1M descendant set', '1M descendant opening', '1M descendant closing', '1M descendant chain') {
        Copy-Item -LiteralPath $million -Destination $edit
    } elseif ($name -eq '3k insert after') {
        Copy-Item -LiteralPath $lists -Destination $edit
    } elseif ($name -eq '12k named branches') {
        Copy-Item -LiteralPath $namedBranches -Destination $edit
    } elseif ($name -eq '400k untracked hits') {
        Copy-Item -LiteralPath $dense -Destination $edit
    } elseif ($name -in '120k wrapped lines','120k wrapped undo') {
        Copy-Item -LiteralPath $manyLines -Destination $edit
        if ($name -eq '120k wrapped undo') { $null = Measure-LqProcess $exe $cases['120k wrapped lines'] }
    } elseif ($name -in '12k styled replace','12k direct text') {
        Copy-Item -LiteralPath $styled -Destination $edit
    } elseif ($name -eq '8k cells patch') {
        Copy-Item -LiteralPath $tallTable -Destination $edit
    } elseif ($name -eq '2k cell formulas patch') {
        Copy-Item -LiteralPath $formulaCell -Destination $edit
    } elseif ($name -eq '2k cell repeats patch') {
        Copy-Item -LiteralPath $repeatCell -Destination $edit
    } elseif ($name -eq '2k cell notes patch') {
        Copy-Item -LiteralPath $noteCell -Destination $edit
    } elseif ($name -eq '400 table rows replay') {
        Copy-Item -LiteralPath $table -Destination $edit
    } elseif ($name -in '40k dated edit', '40k dated deletion', '40k replace paragraph', '40k dated undo') {
        Copy-Item -LiteralPath $dated -Destination $edit
        if ($name -eq '40k dated undo') { $null = Measure-LqProcess $exe $cases['40k dated edit'] }
    } elseif ($name -like '800 *') {
        Copy-Item -LiteralPath $review -Destination $edit
    } elseif ($name -eq '80 untracked boxes undo') {
        Copy-Item -LiteralPath $boxedText -Destination $edit
        $null = Measure-LqProcess $exe $cases['20 untracked boxes']
    } elseif ($name -like '20 untracked boxes*') {
        Copy-Item -LiteralPath $deepDelete -Destination $edit
        if ($name -eq '20 untracked boxes undo') { $null = Measure-LqProcess $exe $cases['20 untracked boxes'] }
    } elseif ($name -in '20k sparse replace', '20k sparse undo') {
        Copy-Item -LiteralPath $sparseEdit -Destination $edit
        if ($name -eq '20k sparse undo') { $null = Measure-LqProcess $exe $cases['20k sparse replace'] }
    } elseif ($name -in '20k tracked replace', '20k undo', '20k delete one', '20k untracked delete', '20k insert one', '20k insert undo') {
        # Recreate the same isolated input and use this binary's own snapshot.
        Copy-Item -LiteralPath $large -Destination $edit
        if ($name -eq '20k insert undo') { $null = Measure-LqProcess $exe $cases['20k insert one'] }
        if ($name -eq '20k undo') { $null = Measure-LqProcess $exe $replace }
    }
    Measure-LqProcess $exe $cases[$name] -Pipe:($name -like '* pipe')
}
function Get-RunMedian([double[]] $Values) {
    [Array]::Sort($Values)
    $middle = [Math]::Floor($Values.Length / 2)
    if ($Values.Length % 2) { return $Values[$middle] }
    return ($Values[$middle - 1] + $Values[$middle]) / 2
}
foreach ($name in $cases.Keys) {
    if ($name -notmatch $Filter) { continue }
    $config = @{ refresh = 'none'; trackChanges = $name -notlike '* untracked *' }
    foreach ($cwd in $workspaces.Values) {
        Set-Content -LiteralPath "$cwd/.lq/config.json" -Value (ConvertTo-Json $config) -Encoding utf8NoBOM
    }
    $runs = @{}
    # Warm up in the rotation immediately preceding the first sample.
    # On Windows, consecutive launches of the same file have a distinct
    # cost. Starting with the same warm-up order favors the first binary.
    for ($j = 0; $j -lt $executables.Count; $j++) {
        $exe = $executables[$j - 1]
        $null = Measure-Workload $exe $name
        $runs[$exe.FullName] = @()
    }
    for ($i = 0; $i -lt $Samples; $i++) {
        # Rotate the first binary each round. With two builds, an even
        # sample count balances order-dependent file and snapshot costs.
        for ($j = 0; $j -lt $executables.Count; $j++) {
            $exe = $executables[($i + $j) % $executables.Count]
            $runs[$exe.FullName] += Measure-Workload $exe $name
        }
    }
    foreach ($exe in $executables) {
        $results = $runs[$exe.FullName]
        [pscustomobject]@{
            Workload = $name
            Binary = $exe.Name
            Bytes = $exe.Length
            MS = [math]::Round((Get-RunMedian $results.MS), 2)
            PeakMiB = [math]::Round((Get-RunMedian $results.MiB), 2)
        }
    }
}

# Keep failed runs for inspection. On success remove only the fresh directory
# we created, after checking its absolute destination and rejecting links.
if ($KeepInputs) {
    Write-Verbose "Inputs retained in $dir" -Verbose
} else {
    $created = Get-Item -LiteralPath $dir
    if ($created.Parent.FullName -ne $measure.FullName -or $created.Name -cne $run -or
        $created.LinkType -or $measure.LinkType -or $measure.Parent.LinkType) {
        throw "Unexpected benchmark directory. Retained $dir"
    }
    Remove-Item -LiteralPath $created.FullName -Recurse -Force
}
