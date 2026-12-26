//! Work-area citation chips from LyX `.citeengine` CiteFormat (053).

use crate::ast::{Document, NodeId};
use crate::bib::{Citation, author_surnames};
use crate::text_utils::{header_value, inset_param, split_keys};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

const MAX_EXPAND_PASSES: i32 = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum CiteEngineType {
    Default,
    Authoryear,
    Numerical,
    Notes,
}

impl CiteEngineType {
    fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "authoryear" => Self::Authoryear,
            "numerical" => Self::Numerical,
            "notes" => Self::Notes,
            _ => Self::Default,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct CiteSettings {
    pub engine: String,
    pub engine_type: CiteEngineType,
    pub biblatex_citestyle: String,
}

impl Default for CiteSettings {
    fn default() -> Self {
        Self {
            engine: "basic".into(),
            engine_type: CiteEngineType::Default,
            biblatex_citestyle: String::new(),
        }
    }
}

#[derive(Clone, Debug, Default)]
struct FormatMaps {
    macros: HashMap<String, String>,
    styles: HashMap<String, String>,
}

#[derive(Clone, Debug)]
pub(crate) struct CiteEngine {
    max_cite_names: usize,
    aliases: HashMap<String, String>,
    qualified: HashSet<String>,
    default: FormatMaps,
    authoryear: FormatMaps,
    numerical: FormatMaps,
    notes: FormatMaps,
}

/// A format lookup is shared across a render. The document's selected type
/// overrides individual defaults and inherits every other definition.
struct Formats<'a> {
    macros: Definitions<'a>,
    styles: Definitions<'a>,
}

struct Definitions<'a> {
    base: &'a HashMap<String, String>,
    overrides: Option<&'a HashMap<String, String>>,
}

impl<'a> Definitions<'a> {
    fn get(&self, key: &str) -> Option<&'a String> {
        self.overrides
            .and_then(|m| m.get(key))
            .or_else(|| self.base.get(key))
    }

    fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }
}

impl CiteEngine {
    fn maps(&self, ty: CiteEngineType) -> Formats<'_> {
        let overrides = match ty {
            CiteEngineType::Default => None,
            CiteEngineType::Authoryear => Some(&self.authoryear),
            CiteEngineType::Numerical => Some(&self.numerical),
            CiteEngineType::Notes => Some(&self.notes),
        };
        Formats {
            macros: Definitions {
                base: &self.default.macros,
                overrides: overrides.map(|m| &m.macros),
            },
            styles: Definitions {
                base: &self.default.styles,
                overrides: overrides.map(|m| &m.styles),
            },
        }
    }
}

pub(crate) fn document_cite_settings(ast: &Document) -> CiteSettings {
    let engine = header_value(ast, "cite_engine").filter(|s| !s.is_empty());
    CiteSettings {
        engine: engine.unwrap_or("basic").into(),
        engine_type: CiteEngineType::parse(
            header_value(ast, "cite_engine_type").unwrap_or_default(),
        ),
        biblatex_citestyle: header_value(ast, "biblatex_citestyle")
            .unwrap_or_default()
            .into(),
    }
}

pub(crate) fn citeengines_dir_from_layouts(layouts_dir: Option<&Path>) -> Option<PathBuf> {
    layouts_dir
        .and_then(|d| d.parent())
        .map(|p| p.join("citeengines"))
}

pub(crate) fn load_cite_engine(layouts_dir: Option<&Path>, engine: &str) -> Option<CiteEngine> {
    if !engine
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    let dir = citeengines_dir_from_layouts(layouts_dir)?;
    let path = dir.join(format!("{engine}.citeengine"));
    let text = std::fs::read_to_string(path).ok()?;
    Some(parse_cite_engine_file(&text))
}

pub(crate) fn parse_cite_engine_file(text: &str) -> CiteEngine {
    let mut engine = CiteEngine {
        max_cite_names: 2,
        aliases: HashMap::new(),
        qualified: HashSet::new(),
        default: FormatMaps::default(),
        authoryear: FormatMaps::default(),
        numerical: FormatMaps::default(),
        notes: FormatMaps::default(),
    };
    let mut lines = text.lines().peekable();
    while let Some(raw) = lines.next() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (kw, rest) = split_key_rest(line);
        match kw.to_ascii_lowercase().as_str() {
            "maxcitenames" => {
                if let Ok(n) = rest.trim().parse::<usize>() {
                    engine.max_cite_names = n.max(1);
                }
            }
            "citeengine" => {
                parse_cite_engine_block(rest, &mut lines, &mut engine);
            }
            "citeformat" => {
                let ty = CiteEngineType::parse(rest);
                parse_cite_format_block(&mut lines, maps_mut(&mut engine, ty));
            }
            _ => {}
        }
    }
    engine
}

fn maps_mut(engine: &mut CiteEngine, ty: CiteEngineType) -> &mut FormatMaps {
    match ty {
        CiteEngineType::Default => &mut engine.default,
        CiteEngineType::Authoryear => &mut engine.authoryear,
        CiteEngineType::Numerical => &mut engine.numerical,
        CiteEngineType::Notes => &mut engine.notes,
    }
}

fn parse_cite_engine_block<'a>(
    _header_rest: &str,
    lines: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
    engine: &mut CiteEngine,
) {
    for raw in lines.by_ref() {
        let line = raw.trim();
        if line.eq_ignore_ascii_case("end") {
            break;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        parse_cite_command_line(line, engine);
    }
}

fn parse_cite_command_line(line: &str, engine: &mut CiteEngine) {
    // LyX strips spaces and tabs before scanning.
    let def: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    if def.is_empty() || def.starts_with('#') {
        return;
    }
    let mut mode = CmdScan::LyxName;
    let mut oldmode = CmdScan::LyxName;
    let mut lyx_cmd = String::new();
    let mut alias = String::new();
    let mut has_qualified = false;
    for ch in def.chars() {
        match ch {
            '|' => mode = CmdScan::Alias,
            '=' => mode = CmdScan::LatexCmd,
            '<' => {
                oldmode = mode;
                mode = CmdScan::StarDesc;
            }
            '>' => mode = oldmode,
            '$' => has_qualified = true,
            '*' | '[' | ']' => {}
            _ => match mode {
                CmdScan::Alias => alias.push(ch),
                CmdScan::LyxName => lyx_cmd.push(ch),
                CmdScan::LatexCmd | CmdScan::StarDesc => {}
            },
        }
    }
    if let Some((_, name)) = lyx_cmd.split_once('@') {
        lyx_cmd = name.to_string();
    }
    if let Some(first) = lyx_cmd.chars().next()
        && first.is_uppercase()
    {
        let rest: String = lyx_cmd.chars().skip(1).collect();
        lyx_cmd = format!("{}{rest}", first.to_lowercase());
    }
    if has_qualified && !lyx_cmd.is_empty() {
        engine.qualified.insert(lyx_cmd.clone());
    }
    if !alias.is_empty() {
        for a in alias.split(',') {
            let a = a.trim();
            if !a.is_empty() {
                engine.aliases.insert(a.to_string(), lyx_cmd.clone());
            }
        }
    }
}

#[derive(Clone, Copy)]
enum CmdScan {
    LyxName,
    Alias,
    LatexCmd,
    StarDesc,
}

fn parse_cite_format_block<'a>(
    lines: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
    maps: &mut FormatMaps,
) {
    for raw in lines.by_ref() {
        let line = raw.trim_start().trim_end_matches(['\r']);
        let trimmed = line.trim();
        if trimmed.eq_ignore_ascii_case("end") {
            break;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let (key, rest) = split_key_rest(line.trim_start());
        if key.is_empty() {
            continue;
        }
        if key.starts_with('!') || key.starts_with('_') || key.starts_with("B_") {
            maps.macros.insert(key.to_string(), rest.to_string());
        } else {
            maps.styles.insert(key.to_string(), rest.to_string());
        }
    }
}

/// First token, then the remainder after one separating whitespace character (LyX Lexer).
fn split_key_rest(line: &str) -> (&str, &str) {
    match line.find(|c: char| c.is_whitespace()) {
        Some(i) => {
            let key = &line[..i];
            let after = &line[i..];
            let ch = after.chars().next().map(|c| c.len_utf8()).unwrap_or(0);
            (key, &after[ch..])
        }
        None => (line, ""),
    }
}

pub(super) fn keys(doc: &Document, block: NodeId) -> impl Iterator<Item = &str> {
    split_keys(
        inset_param(doc, block, "key")
            .filter(|s| !s.is_empty())
            .or_else(|| inset_param(doc, block, "name"))
            .unwrap_or(""),
    )
}

struct CiteChip<'a> {
    command: &'a str,
    keys: Vec<&'a str>,
    before: &'a str,
    after: &'a str,
    pretextlist: &'a str,
    posttextlist: &'a str,
}

pub(super) fn label<'a>(
    ctx: &'a super::RenderCtx<'_>,
    node: NodeId,
    outline: bool,
) -> (&'a str, String) {
    let doc = ctx.doc();
    let get = |key| inset_param(doc, node, key).unwrap_or("");
    let chip = CiteChip {
        command: inset_param(doc, node, "LatexCommand").unwrap_or("citation"),
        keys: keys(doc, node).collect(),
        before: get("before"),
        after: get("after"),
        pretextlist: get("pretextlist"),
        posttextlist: get("posttextlist"),
    };
    let first = chip.keys.first().copied().unwrap_or("");
    let mut text = if outline && ctx.bib.is_empty() {
        // InsetCitation::basicLabel, before a database is available.
        let mut basic = format!("[{}", chip.keys.join(", "));
        if !chip.after.is_empty() {
            basic.push_str(", ");
            basic.push_str(chip.after);
        }
        basic.push(']');
        basic
    } else {
        let (settings, engine) = ctx.resources.citations();
        format_citation_chip(&chip, settings, engine, &ctx.bib)
    };
    // LyX shortens the middle of screenLabel at 45 characters. The
    // expanded reading pane retains the complete label for selection.
    if outline && text.chars().nth(45).is_some() {
        let start = text.char_indices().nth(21).unwrap().0;
        let end = text.char_indices().rev().nth(21).unwrap().0;
        text.replace_range(start..end, "…");
    }
    (first, text)
}

fn format_citation_chip(
    chip: &CiteChip<'_>,
    settings: &CiteSettings,
    engine: Option<&CiteEngine>,
    bib: &HashMap<String, Citation>,
) -> String {
    let Some(engine) = engine else {
        return fallback_author_year(chip.command, &chip.keys, bib);
    };
    let maps = engine.maps(settings.engine_type);
    let (style, force_upper, starred) = resolve_style(chip.command, engine, &maps);
    let Some(format) = maps.styles.get(&style).or_else(|| maps.styles.get("cite")) else {
        return fallback_author_year(chip.command, &chip.keys, bib);
    };
    if chip.keys.is_empty() {
        return "No citations selected!".into();
    }
    let qualified = engine.qualified.contains(&style)
        && (chip.keys.len() > 1 || !chip.pretextlist.is_empty() || !chip.posttextlist.is_empty());
    let mut pretexts = Notes::parse(chip.pretextlist);
    let mut posttexts = Notes::parse(chip.posttextlist);
    let item = CiteItem {
        text_before: chip.before,
        text_after: chip.after,
        force_upper,
        starred,
        is_qualified: qualified,
        biblatex_citestyle: &settings.biblatex_citestyle,
        max_cite_names: engine.max_cite_names,
        macros: maps.macros,
    };
    // LyX defers a "next" clause by returning a fragment of CiteFormat
    // for the following key. Keep the completed part of the chip out of
    // later passes, including the often much longer rich-text markup.
    let mut pending = std::borrow::Cow::Borrowed(format.as_str());
    let mut output = String::new();
    for (i, &key) in chip.keys.iter().enumerate() {
        let ctx = KeyCtx {
            key,
            pretext: pretexts.take(key),
            posttext: posttexts.take(key),
            citation: bib.get(key),
            next: i + 1 != chip.keys.len(),
            second: i == 1,
        };
        let Some(mut expanded) = expand_format(&pending, &ctx, &item) else {
            return "ERROR!".into();
        };
        if !ctx.next || !expanded.contains('%') {
            output.push_str(&expanded);
            break;
        }
        let split = stable_prefix(&expanded);
        output.push_str(&expanded[..split]);
        expanded.drain(..split);
        pending = std::borrow::Cow::Owned(expanded);
    }
    process_richtext(&output)
}

struct CiteItem<'a> {
    text_before: &'a str,
    text_after: &'a str,
    force_upper: bool,
    starred: bool,
    is_qualified: bool,
    biblatex_citestyle: &'a str,
    max_cite_names: usize,
    macros: Definitions<'a>,
}

struct KeyCtx<'a> {
    key: &'a str,
    pretext: &'a str,
    posttext: &'a str,
    citation: Option<&'a Citation>,
    next: bool,
    second: bool,
}

fn resolve_style(command: &str, engine: &CiteEngine, maps: &Formats<'_>) -> (String, bool, bool) {
    let mut style = command.trim().to_string();
    let mut force_upper = false;
    let mut starred = false;
    if let Some(first) = style.chars().next()
        && first.is_uppercase()
    {
        force_upper = true;
        let rest: String = style.chars().skip(1).collect();
        style = format!("{}{rest}", first.to_lowercase());
    }
    if style.ends_with('*') {
        starred = true;
        style.pop();
    }
    if !maps.styles.contains_key(&style)
        && let Some(alias) = engine.aliases.get(&style)
    {
        style = alias.clone();
    }
    (style, force_upper, starred)
}

// A qualified list can contain the same key several times, interleaved
// with other citations. Consume the notes in occurrence order for each key.
#[derive(Default)]
struct Notes<'a>(HashMap<&'a str, VecDeque<&'a str>>);

impl<'a> Notes<'a> {
    fn parse(text: &'a str) -> Self {
        let mut notes = Self::default();
        for pair in text.split('\t').filter(|p| !p.is_empty()) {
            let (key, note) = pair.split_once(' ').unwrap_or((pair, ""));
            notes.0.entry(key).or_default().push_back(note);
        }
        notes
    }

    fn take(&mut self, key: &str) -> &'a str {
        self.0
            .get_mut(key)
            .and_then(VecDeque::pop_front)
            .unwrap_or_default()
    }
}

// A leading brace belongs to an option. A rich-text region that spans
// a substitution must be read as a whole on the next pass.
fn stable_prefix(text: &str) -> usize {
    let first = text.find('%').unwrap_or(text.len());
    let prefix = &text[..first];
    if let Some(start) = prefix.rfind("{!")
        && !prefix[start..].contains("!}")
    {
        return start;
    }
    first - usize::from(prefix.ends_with('{'))
}

// Macros and selected option branches are borrowed slices of the engine.
// Save the current tail when entering a definition instead of copying it
// onto the end of that definition. A cycle through a conditional shares
// the same work limit as any other cycle.
fn expand_format(format: &str, ctx: &KeyCtx<'_>, item: &CiteItem<'_>) -> Option<String> {
    let mut pending = vec![format];
    let mut out = String::new();
    let mut rich = false;
    let mut macros = 0;
    while let Some(mut text) = pending.pop() {
        while !text.is_empty() {
            if let Some(after) = text.strip_prefix('%') {
                let (key, rest) = after.split_once('%')?;
                if key.contains('{') {
                    return None;
                }
                text = rest;
                if key.starts_with('!') {
                    macros += 1;
                    if macros > MAX_EXPAND_PASSES {
                        return None;
                    }
                    if let Some(definition) = item.macros.get(key) {
                        if !text.is_empty() {
                            pending.push(text);
                        }
                        text = definition;
                    }
                } else if key.starts_with("B_") || key.starts_with('_') {
                    if let Some(value) = item.macros.get(key) {
                        out.push_str(&strip_qt_context(value));
                    }
                } else {
                    out.push_str(&get_value_for_key(key, ctx, item));
                }
            } else if text.starts_with("{%") {
                let option = parse_options(text, 0)?;
                text = option.rest;
                if option.key == "next" && ctx.next {
                    out.push_str(option.yes);
                    continue;
                }
                let selected = (option.key == "second" && ctx.second)
                    || !get_value_for_key(option.key, ctx, item).is_empty();
                if !text.is_empty() {
                    pending.push(text);
                }
                text = if selected { option.yes } else { option.no };
            } else if let Some(rest) = text.strip_prefix("{!") {
                rich = true;
                out.push_str("{!");
                text = rest;
            } else if rich && text.starts_with("!}") {
                rich = false;
                out.push_str("!}");
                text = &text[2..];
            } else {
                let ch = text.chars().next()?;
                out.push(ch);
                text = &text[ch.len_utf8()..];
            }
        }
    }
    (!rich).then_some(out)
}

struct Conditional<'a> {
    key: &'a str,
    yes: &'a str,
    no: &'a str,
    rest: &'a str,
}

fn parse_options(format: &str, depth: usize) -> Option<Conditional<'_>> {
    // Bound malformed nested templates independently of how many keys
    // there are. Repeated "next" clauses need no parser recursion.
    if depth >= 64 {
        return None;
    }
    let (key, tail) = format.strip_prefix("{%")?.split_once('%')?;
    let (yes, tail) = get_clause(tail, depth)?;
    let (no, tail) = if tail.starts_with("[[") {
        get_clause(tail, depth)?
    } else {
        ("", tail)
    };
    Some(Conditional {
        key,
        yes,
        no,
        rest: tail.strip_prefix('}')?,
    })
}

fn get_clause(format: &str, depth: usize) -> Option<(&str, &str)> {
    let body = format.strip_prefix("[[")?;
    let mut text = body;
    while !text.is_empty() {
        if let Some(rest) = text.strip_prefix("]]") {
            return Some((&body[..body.len() - text.len()], rest));
        }
        if text.starts_with("{%") {
            text = parse_options(text, depth + 1)?.rest;
        } else {
            text = &text[text.chars().next()?.len_utf8()..];
        }
    }
    None
}

fn process_richtext(s: &str) -> String {
    let mut ret = String::new();
    let mut chars = s.chars().peekable();
    let mut scanning_rich = false;
    while let Some(ch) = chars.next() {
        if ch == '{' && chars.peek() == Some(&'!') {
            scanning_rich = true;
            chars.next();
            continue;
        }
        if scanning_rich && ch == '!' && chars.peek() == Some(&'}') {
            scanning_rich = false;
            chars.next();
            continue;
        }
        if !scanning_rich {
            ret.push(ch);
        }
    }
    ret
}

fn strip_qt_context(s: &str) -> String {
    match s.find("[[") {
        Some(i) => s[..i].to_string(),
        None => s.to_string(),
    }
}

fn get_value_for_key(oldkey: &str, ctx: &KeyCtx<'_>, item: &CiteItem<'_>) -> String {
    let mut key = oldkey;
    if let Some(rest) = key.strip_prefix("clean:") {
        key = rest;
    }
    let field = bib_field(ctx.citation, key);
    if !field.is_empty() {
        return field;
    }
    if key == "dialog" || key == "export" {
        return String::new();
    }
    if key == "ifstar" && item.starred {
        return "x".into();
    }
    if key == "ifqualified" && item.is_qualified {
        return "x".into();
    }
    if key == "key" {
        return ctx.key.to_string();
    }
    if key == "label" || key == "numericallabel" || key == "modifier" {
        return String::new();
    }
    if let Some(styles) = key.strip_prefix("ifstyle:") {
        let cs = item.biblatex_citestyle;
        if styles.split(',').any(|s| s.trim() == cs) {
            return "x".into();
        }
        return String::new();
    }
    if key.starts_with("abbrvciteauthor") {
        return cite_authors(ctx, item, false, false, key.ends_with('&'));
    }
    if key.starts_with("fullciteauthor") {
        return cite_authors(ctx, item, true, false, key.ends_with('&'));
    }
    if key.starts_with("forceabbrvciteauthor") {
        return cite_authors(ctx, item, false, true, key.ends_with('&'));
    }
    if key == "textbefore" {
        return item.text_before.into();
    }
    if key == "textafter" {
        return item.text_after.into();
    }
    if key == "curpretext" {
        return ctx.pretext.into();
    }
    if key == "curposttext" {
        return ctx.posttext.into();
    }
    if key == "year" {
        return ctx
            .citation
            .and_then(|c| c.year.clone())
            .unwrap_or_default();
    }
    if key == "title" {
        return ctx
            .citation
            .and_then(|c| c.title.clone())
            .unwrap_or_default();
    }
    String::new()
}

fn bib_field(c: Option<&Citation>, key: &str) -> String {
    let Some(c) = c else {
        return String::new();
    };
    match key {
        "author" => c.author.clone().unwrap_or_default(),
        "year" => c.year.clone().unwrap_or_default(),
        "title" => c.title.clone().unwrap_or_default(),
        "journal" => c.journal.clone().unwrap_or_default(),
        "volume" => c.volume.clone().unwrap_or_default(),
        "number" => c.number.clone().unwrap_or_default(),
        "pages" => c.pages.clone().unwrap_or_default(),
        "doi" => c.doi.clone().unwrap_or_default(),
        "publisher" => c.publisher.clone().unwrap_or_default(),
        "booktitle" => c.booktitle.clone().unwrap_or_default(),
        _ => String::new(),
    }
}

fn cite_authors(
    ctx: &KeyCtx<'_>,
    item: &CiteItem<'_>,
    full: bool,
    forceshort: bool,
    amp: bool,
) -> String {
    let surnames = author_surnames(ctx.citation.and_then(|c| c.author.as_deref()));
    if surnames.is_empty() {
        return String::new();
    }
    let etal = strip_qt_context(
        item.macros
            .get("B_etal")
            .map(String::as_str)
            .unwrap_or(" et al."),
    );
    let namesep = strip_qt_context(
        item.macros
            .get("B_namesep")
            .map(String::as_str)
            .unwrap_or(", "),
    );
    let lastnamesep = if amp {
        strip_qt_context(
            item.macros
                .get("B_lastampnamesep")
                .map(String::as_str)
                .unwrap_or(""),
        )
    } else {
        strip_qt_context(
            item.macros
                .get("B_lastnamesep")
                .map(String::as_str)
                .unwrap_or(", and "),
        )
    };
    let pairnamesep = if amp {
        strip_qt_context(
            item.macros
                .get("B_amppairnamesep")
                .map(String::as_str)
                .unwrap_or(""),
        )
    } else {
        strip_qt_context(
            item.macros
                .get("B_pairnamesep")
                .map(String::as_str)
                .unwrap_or(" and "),
        )
    };
    let n = surnames.len();
    let collapse = (forceshort && n > 1) || (!full && n > item.max_cite_names);
    let mut ret = if collapse || surnames.iter().any(|s| s.eq_ignore_ascii_case("others")) {
        if surnames[0].eq_ignore_ascii_case("others") {
            etal.trim_start().to_string()
        } else {
            format!("{}{etal}", surnames[0])
        }
    } else {
        let mut out = String::new();
        for (i, name) in surnames.iter().enumerate() {
            if name.eq_ignore_ascii_case("others") {
                out.push_str(&etal);
                break;
            }
            if i > 0 && i + 1 == n {
                if n == 2 {
                    out.push_str(&pairnamesep);
                } else {
                    out.push_str(&lastnamesep);
                }
            } else if i > 0 {
                out.push_str(&namesep);
            }
            out.push_str(name);
        }
        out
    };
    if item.force_upper
        && let Some(c) = ret.chars().next()
        && c.is_lowercase()
    {
        let rest: String = ret.chars().skip(1).collect();
        ret = format!("{}{rest}", c.to_uppercase());
    }
    ret
}

fn fallback_author_year(command: &str, keys: &[&str], bib: &HashMap<String, Citation>) -> String {
    enum Part {
        Raw(String),
        Named { who: String, year: String },
    }
    let parts: Vec<Part> = keys
        .iter()
        .map(|&key| {
            let Some(c) = bib.get(key) else {
                return Part::Raw(key.to_owned());
            };
            let surnames = author_surnames(c.author.as_deref());
            let who = match surnames.as_slice() {
                [] => "Unknown".into(),
                [one] => one.clone(),
                [first, ..] => format!("{first} et al."),
            };
            Part::Named {
                who,
                year: c.year.clone().unwrap_or_default(),
            }
        })
        .collect();
    let parenthetical = command == "citep" || command == "parencite" || command == "cite";
    if parenthetical {
        format!(
            "({})",
            parts
                .iter()
                .map(|p| match p {
                    Part::Raw(s) => s.clone(),
                    Part::Named { who, year } => format!("{who} {year}").trim().to_string(),
                })
                .collect::<Vec<_>>()
                .join("; ")
        )
    } else {
        parts
            .iter()
            .map(|p| match p {
                Part::Raw(s) => s.clone(),
                Part::Named { who, year } => format!("{who} ({year})"),
            })
            .collect::<Vec<_>>()
            .join("; ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;
    use std::path::PathBuf;

    fn fixtures() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
    }

    fn stock_citeengines() -> Option<PathBuf> {
        let layouts = crate::schema::get_default_layouts_dir();
        let dir = layouts.parent()?.join("citeengines");
        dir.is_dir().then_some(dir)
    }

    fn load_stock(name: &str) -> Option<CiteEngine> {
        let dir = stock_citeengines()?;
        let text = std::fs::read_to_string(dir.join(format!("{name}.citeengine"))).ok()?;
        Some(parse_cite_engine_file(&text))
    }

    fn parse_fixture(rel: &str) -> Document {
        let text = std::fs::read_to_string(fixtures().join(rel)).expect("fixture");
        parse(&text, false).expect("parse")
    }

    fn cit(key: &str, author: &str, year: &str) -> Citation {
        Citation {
            key: key.into(),
            author: Some(author.into()),
            year: Some(year.into()),
            ..Citation::default()
        }
    }

    fn bib_map(entries: &[Citation]) -> HashMap<String, Citation> {
        entries.iter().map(|c| (c.key.clone(), c.clone())).collect()
    }

    fn chip(
        engine: &CiteEngine,
        settings: &CiteSettings,
        command: &str,
        keys: &[&str],
        before: &str,
        after: &str,
        bib: &HashMap<String, Citation>,
    ) -> String {
        format_citation_chip(
            &CiteChip {
                command,
                keys: keys.to_vec(),
                before,
                after,
                pretextlist: "",
                posttextlist: "",
            },
            settings,
            Some(engine),
            bib,
        )
    }

    #[test]
    fn header_cite_engine_basic_and_biblatex() {
        let basic = document_cite_settings(&parse_fixture("Synthetic/cite_dedup.lyx"));
        assert_eq!(basic.engine, "basic");
        assert_eq!(basic.engine_type, CiteEngineType::Default);
        let biblatex = document_cite_settings(&parse_fixture("my_template.lyx"));
        assert_eq!(biblatex.engine, "biblatex");
        assert_eq!(biblatex.engine_type, CiteEngineType::Authoryear);
        assert_eq!(biblatex.biblatex_citestyle, "authoryear");
    }

    #[test]
    fn parse_stock_citeengines_and_missing_file_is_none() {
        let Some(basic) = load_stock("basic") else {
            return;
        };
        let maps = basic.maps(CiteEngineType::Default);
        assert_eq!(maps.macros.get("!open").map(String::as_str), Some("["));
        assert!(maps.styles.contains_key("cite"));
        assert!(maps.styles.contains_key("nocite"));
        assert_eq!(basic.max_cite_names, 2);

        let Some(natbib) = load_stock("natbib") else {
            return;
        };
        assert_eq!(natbib.max_cite_names, 2);
        let ay = natbib.maps(CiteEngineType::Authoryear);
        assert_eq!(ay.macros.get("!open").map(String::as_str), Some("("));
        assert!(ay.styles.contains_key("citep"));

        let Some(biblatex) = load_stock("biblatex") else {
            return;
        };
        assert_eq!(biblatex.max_cite_names, 3);
        assert_eq!(
            biblatex.aliases.get("citealt").map(String::as_str),
            Some("cite")
        );
        let by = biblatex.maps(CiteEngineType::Authoryear);
        assert!(by.styles.contains_key("citet"));
        assert!(by.styles.contains_key("citep"));

        assert!(load_cite_engine(Some(Path::new("/no/such/layouts")), "basic").is_none());
    }

    #[test]
    fn expander_six_diag_cases() {
        let alpha = cit("alpha", "Alpha Author", "2020");
        let beta = cit("beta", "Beta Author", "2019");
        let bib = bib_map(&[alpha, beta]);

        let Some(basic) = load_stock("basic") else {
            return;
        };
        let basic_set = CiteSettings {
            engine: "basic".into(),
            engine_type: CiteEngineType::Default,
            biblatex_citestyle: String::new(),
        };
        assert_eq!(
            chip(
                &basic,
                &basic_set,
                "cite",
                &["alpha", "beta", "alpha"],
                "",
                "",
                &bib
            ),
            "[#alpha, #beta, #alpha]"
        );
        assert_eq!(
            chip(
                &basic,
                &basic_set,
                "cite",
                &["alpha"],
                "",
                "Chapter 3",
                &bib
            ),
            "[#alpha, Chapter 3]"
        );
        assert_eq!(
            chip(&basic, &basic_set, "nocite", &["alpha"], "", "", &bib),
            "alpha (not cited)"
        );

        let Some(natbib) = load_stock("natbib") else {
            return;
        };
        let nat_set = CiteSettings {
            engine: "natbib".into(),
            engine_type: CiteEngineType::Authoryear,
            biblatex_citestyle: String::new(),
        };
        assert_eq!(
            chip(&natbib, &nat_set, "citep", &["beta"], "cf.", "p. 42", &bib),
            "(cf. Author, 2019, p. 42)"
        );

        let Some(biblatex) = load_stock("biblatex") else {
            return;
        };
        let bib_set = CiteSettings {
            engine: "biblatex".into(),
            engine_type: CiteEngineType::Authoryear,
            biblatex_citestyle: "authoryear".into(),
        };
        assert_eq!(
            chip(&biblatex, &bib_set, "citet", &["alpha"], "", "", &bib),
            "Author (2020)"
        );
        assert_eq!(
            chip(
                &biblatex,
                &bib_set,
                "citep",
                &["beta"],
                "cf.",
                "p. 42",
                &bib
            ),
            "(cf. Author 2019, p. 42)"
        );
    }

    #[test]
    fn missing_engine_falls_back_to_author_year() {
        let bib = bib_map(&[cit("alpha", "Alpha Author", "2020")]);
        let text = fallback_author_year("cite", &["alpha"], &bib);
        assert_eq!(text, "(Author 2020)");
    }
}
