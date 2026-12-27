//! Resolve a LyX Info command to one toolbar icon. Follow the order in
//! GuiApplication::iconInfo. An exact file beats its alias, then come the
//! command-specific alternatives and finally the command without arguments.
use super::{base64_encode, magick_png_bytes, png_data_uri};
use crate::inline_inset::unescape_param;
use crate::paths::{TextReadError, read_text_file};
use flate2::read::GzDecoder;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub(crate) struct Icon {
    pub file: String,
    pub source_attr: Option<Rc<str>>,
}

/// Files, aliases and theme choices are stable for one render, including its
/// child documents. Multiple commands can resolve to the same image.
#[derive(Default)]
pub(crate) struct Icons {
    dir: Option<PathBuf>,
    aliases: Option<Vec<(String, String)>>,
    ipa: HashSet<String>,
    requests: HashMap<String, Icon>,
    shared: Option<Vec<String>>,
    images: HashMap<String, Option<Rc<str>>>,
}

impl Icons {
    pub fn new(dir: Option<PathBuf>, share: bool) -> Self {
        Self {
            dir,
            shared: share.then(Vec::new),
            ..Self::default()
        }
    }

    /// Only the VS Code pipe opts in. All bytes in the table come from
    /// the two data URI encoders, so no document text can close a template.
    pub fn finish(self, html: &mut String) {
        if let Some(images) = self.shared
            && !images.is_empty()
        {
            html.push_str("<template data-lq-icons>");
            for (i, image) in images.iter().enumerate() {
                if i != 0 {
                    html.push('\n');
                }
                html.push_str(image);
            }
            html.push_str("</template>");
        }
    }

    pub fn lookup(
        &mut self,
        arg: &str,
        magick: Option<&Path>,
        warnings: &mut crate::preview::Warnings,
    ) -> &Icon {
        if self.requests.contains_key(arg) {
            return &self.requests[arg];
        }
        let command = unescape_param(arg.trim());
        let mut icon = Icon {
            file: munge_icon_name(&command),
            source_attr: None,
        };
        if let Some(dir) = self.dir.as_deref() {
            let aliases = self.aliases.get_or_insert_with(|| {
                // LyX checks IPA before the general icons. Only probe its files
                // for names that actually exist in the IPA directory.
                if let Ok(entries) = fs::read_dir(dir.join("ipa")) {
                    for item in entries.flatten() {
                        if let Some(stem) = item.path().file_stem().and_then(|s| s.to_str()) {
                            self.ipa.insert(stem.to_owned());
                        }
                    }
                }
                load_icon_aliases(dir, warnings)
            });
            let candidates = icon_file_bases(&command, aliases);
            let ipa = candidates
                .iter()
                .filter(|name| self.ipa.contains(*name))
                .map(|name| format!("ipa/{name}"));
            for base in ipa.chain(candidates.iter().cloned()) {
                let attr = self.images.entry(base.clone()).or_insert_with(|| {
                    let src = load_icon(dir, &base, magick)?;
                    let attr = match self.shared.as_mut() {
                        Some(images) => {
                            let index = images.len();
                            images.push(src);
                            format!(r#"data-lq-icon="{index}""#)
                        }
                        None => format!(r#"src="{src}""#),
                    };
                    Some(Rc::from(attr))
                });
                if let Some(src) = attr {
                    icon.file = base.rsplit('/').next().unwrap_or(&base).to_owned();
                    icon.source_attr = Some(src.clone());
                    break;
                }
            }
            if icon.source_attr.is_none() {
                icon.file = apply_icon_aliases(&icon.file, aliases);
            }
        }
        self.requests.entry(arg.to_owned()).or_insert(icon)
    }
}

fn load_icon(images: &Path, base: &str, magick: Option<&Path>) -> Option<String> {
    // Info arguments are document text, never arbitrary paths.
    if base.contains(['\\', ':']) || base.split('/').any(|part| matches!(part, "" | "." | "..")) {
        return None;
    }
    let mut compressed = None;
    for theme in ["", "oxygen", "adwaita", "classic"] {
        let file = images.join(theme).join(format!("{base}.svgz"));
        // A successful open is the lookup. Decode that exact handle so a
        // replacement cannot change the icon between checking and reading.
        if let Ok(source) = fs::File::open(&file)
            && source.metadata().is_ok_and(|info| info.is_file())
        {
            if let Some(uri) = svgz_to_svg_data_uri(source) {
                return Some(uri);
            }
            compressed.get_or_insert(file);
        }
    }
    for theme in ["classic", ""] {
        let path = images.join(theme).join(format!("{base}.png"));
        if let Ok(bytes) = fs::read(path)
            && !bytes.is_empty()
        {
            return Some(png_data_uri(&bytes));
        }
    }
    magick_png_bytes(&compressed?, magick).map(|png| png_data_uri(&png))
}

fn svgz_to_svg_data_uri(file: impl Read) -> Option<String> {
    let mut decoder = GzDecoder::new(file);
    let mut svg = String::new();
    decoder.read_to_string(&mut svg).ok()?;
    if !svg.to_ascii_lowercase().contains("<svg") {
        return None;
    }
    Some(format!(
        "data:image/svg+xml;base64,{}",
        base64_encode(svg.as_bytes())
    ))
}

fn munge_icon_name(name: &str) -> String {
    name.replace('\\', "backslash").replace([' ', ';'], "_")
}

fn load_icon_aliases(
    images_dir: &Path,
    warnings: &mut crate::preview::Warnings,
) -> Vec<(String, String)> {
    match read_text_file(&images_dir.join("icon.aliases")) {
        Ok(text) => {
            let mut pairs = Vec::new();
            for raw in text.lines() {
                let line = raw.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let mut parts = line.split_whitespace();
                if let (Some(from), Some(to)) = (parts.next(), parts.next()) {
                    pairs.push((from.to_string(), to.to_string()));
                }
            }
            pairs
        }
        Err(TextReadError::NotUtf8) => {
            warnings.add("icon.aliases exists but is not valid UTF-8.".to_owned());
            Vec::new()
        }
        Err(e) if e.is_not_found() => Vec::new(),
        Err(_) => {
            warnings.add("Could not read icon.aliases.".to_owned());
            Vec::new()
        }
    }
}

fn apply_icon_aliases(name: &str, aliases: &[(String, String)]) -> String {
    let mut out = name.to_string();
    for (from, to) in aliases {
        if out.contains(from.as_str()) {
            out = out.replace(from, to);
        }
    }
    out
}

fn icon_file_bases(command: &str, aliases: &[(String, String)]) -> Vec<String> {
    let mut bases = Vec::new();
    let (action, argument) = command.split_once(' ').unwrap_or((command, ""));
    if !argument.is_empty() {
        with_alias(&mut bases, munge_icon_name(command), aliases);
        match action {
            "math-insert" => {
                if let Some(name) = argument.strip_prefix('\\') {
                    bases.push(format!("math/{}", math_icon(name)));
                }
            }
            "math-delim" | "math-bigdelim" => bases.push(format!("math/{}", math_icon(argument))),
            "call" => bases.push(format!("commands/{argument}")),
            "command-alternatives" => {
                let first = argument.split(';').next().unwrap_or_default();
                bases.push(munge_icon_name(first.trim()));
            }
            _ => {}
        }
    }
    with_alias(&mut bases, action.to_owned(), aliases);
    bases.push("unknown".to_owned());
    bases
}

fn with_alias(names: &mut Vec<String>, name: String, aliases: &[(String, String)]) {
    let alias = apply_icon_aliases(&name, aliases);
    let distinct = name != alias;
    names.push(name);
    if distinct {
        names.push(alias);
    }
}

fn math_icon(argument: &str) -> String {
    let mut name = String::new();
    for ch in argument.chars() {
        let fragment = match ch {
            '_' => "underscore",
            ' ' => "_",
            '(' => "lparen",
            ')' => "rparen",
            '[' => "lbracket",
            ']' => "rbracket",
            '{' => "lbrace",
            '}' => "rbrace",
            '|' => "bars",
            ',' => "thinspace",
            ':' => "mediumspace",
            ';' => "thickspace",
            '!' => "negthinspace",
            _ => {
                name.push(ch);
                continue;
            }
        };
        name.push_str(fragment);
    }
    name
}
