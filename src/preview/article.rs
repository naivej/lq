//! Standalone Preview returns one JSON string with literal image URLs.
//! Keep a single copy of each URL beside the markup and substitute it
//! while escaping the response, after the raster budget is known.
use super::fragment::Fragment;
use super::graphics::ToolbarImage;
use serde::{Serialize, Serializer};
use std::fmt::{self, Display};
use std::ops::Range;

pub(crate) struct Article {
    pub(super) html: Fragment,
    icons: Vec<String>,
    pub(super) rasters: Vec<String>,
}

impl Article {
    pub(super) fn new(html: Fragment, icons: Vec<ToolbarImage>) -> Self {
        Self {
            html,
            icons: icons
                .into_iter()
                .map(|image| {
                    let uri = image.src.expect("standalone toolbar images are complete");
                    format!(r#" src="{uri}""#)
                })
                .collect(),
            rasters: Vec::new(),
        }
    }

    /// A complete image tag belongs to one fragment. Only the renderer
    /// emits literal attribute quotes. Quotes in prose are HTML entities.
    fn replacements<'a>(&'a self, part: &'a str) -> impl Iterator<Item = (Range<usize>, &'a str)> {
        part.match_indices(" data-lq-")
            .filter_map(move |(start, prefix)| {
                let rest = &part[start + prefix.len()..];
                let (values, index) = if let Some(index) = rest.strip_prefix("icon=\"") {
                    (&self.icons, index)
                } else {
                    (&self.rasters, rest.strip_prefix("raster=\"")?)
                };
                let (number, after) = index.split_once('"')?;
                let replacement = values.get(number.parse::<usize>().ok()?)?;
                Some((start..part.len() - after.len(), replacement.as_str()))
            })
    }

    /// The legacy 8 MiB budget includes every occurrence of an icon.
    /// Count before resolving the currently deferred raster attributes.
    pub(super) fn body_bytes(&self, start: usize) -> usize {
        let mut size: usize = self.html.parts().map(str::len).sum();
        size -= start;
        if !self.icons.is_empty() {
            for part in self.html.parts() {
                for (range, attr) in self.replacements(part) {
                    size = (size - range.len()).saturating_add(attr.len());
                }
            }
        }
        size
    }
}

impl Display for Article {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for part in self.html.parts() {
            let mut at = 0;
            if !self.icons.is_empty() || !self.rasters.is_empty() {
                for (range, attr) in self.replacements(part) {
                    f.write_str(&part[at..range.start])?;
                    f.write_str(attr)?;
                    at = range.end;
                }
            }
            f.write_str(&part[at..])?;
        }
        Ok(())
    }
}

impl Serialize for Article {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl From<Article> for String {
    fn from(article: Article) -> Self {
        if article.icons.is_empty() && article.rasters.is_empty() {
            article.html.finish()
        } else {
            article.to_string()
        }
    }
}
