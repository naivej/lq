//! Resolve a LyX Info command to one toolbar icon. Follow the order in
//! GuiApplication::iconInfo. An exact file beats its alias, then come the
//! command-specific alternatives and finally the command without arguments.
use super::{base64_encode, magick_png_bytes, png_data_uri};
use crate::inline_inset::unescape_param;
use crate::paths::{TextReadError, read_text_file};
use flate2::read::GzDecoder;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[derive(serde::Serialize)]
pub(crate) struct ToolbarImage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
}

impl ToolbarImage {
    fn inline(src: String) -> Self {
        Self {
            key: None,
            src: Some(src),
        }
    }
}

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
    shared: Option<Vec<ToolbarImage>>,
    known: Option<HashSet<String>>,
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

    /// The extension retains only its preceding complete page. It can
    /// offer at most 128 SHA-256 keys for already decoded toolbar images.
    pub fn offer(&mut self, keys: &str) {
        self.known = Some(
            keys.as_bytes()
                .as_chunks::<64>()
                .0
                .iter()
                .take(128)
                .filter_map(|chunk| std::str::from_utf8(chunk).ok().map(String::from))
                .collect(),
        );
    }

    pub fn into_images(self) -> Vec<ToolbarImage> {
        self.shared.unwrap_or_default()
    }

    /// A streaming client accepts images separately from the article.
    /// Older column clients expand the template embedded in the page.
    pub fn finish(self, html: &mut String) -> Vec<ToolbarImage> {
        let images = self.shared.unwrap_or_default();
        if self.known.is_some() {
            return images;
        }
        if !images.is_empty() {
            html.push_str("<template data-lq-icons>");
            for (i, image) in images.iter().enumerate() {
                if i != 0 {
                    html.push('\n');
                }
                html.push_str(image.src.as_deref().expect("template images are complete"));
            }
            html.push_str("</template>");
        }
        Vec::new()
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
                    let image = load_icon(dir, &base, magick, self.known.as_ref())?;
                    let attr = match self.shared.as_mut() {
                        Some(images) => {
                            let index = images.len();
                            images.push(image);
                            format!(r#"data-lq-icon="{index}""#)
                        }
                        None => format!(r#"src="{}""#, image.src?),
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

fn load_icon(
    images: &Path,
    base: &str,
    magick: Option<&Path>,
    known: Option<&HashSet<String>>,
) -> Option<ToolbarImage> {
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
            && let Ok(info) = source.metadata()
            && info.is_file()
        {
            if let Some(image) = checked_svg(source, info.len(), known) {
                return Some(image);
            }
            compressed.get_or_insert(file);
        }
    }
    for theme in ["classic", ""] {
        let path = images.join(theme).join(format!("{base}.png"));
        if let Ok(bytes) = fs::read(path)
            && !bytes.is_empty()
        {
            return Some(ToolbarImage::inline(png_data_uri(&bytes)));
        }
    }
    magick_png_bytes(&compressed?, magick).map(|png| ToolbarImage::inline(png_data_uri(&png)))
}

fn checked_svg(
    mut file: fs::File,
    size: u64,
    known: Option<&HashSet<String>>,
) -> Option<ToolbarImage> {
    // The digest covers exactly the compressed bytes we decode. Large
    // files and non-streaming clients can go straight to the inflater.
    const LIMIT: u64 = 256 * 1024;
    if let Some(known) = known
        && size <= LIMIT
    {
        let mut bytes = Vec::with_capacity(size as usize);
        (&mut file).take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 <= LIMIT {
            let key = crate::cache::hash_bytes(&bytes);
            let src = if known.contains(&key) {
                None
            } else {
                Some(svgz_to_svg_data_uri(&bytes[..])?)
            };
            return Some(ToolbarImage {
                key: Some(key),
                src,
            });
        }
        file.rewind().ok()?;
    }
    svgz_to_svg_data_uri(file).map(ToolbarImage::inline)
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
