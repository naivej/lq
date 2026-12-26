//! Resources shared by one render, including all child documents.
//! Use the master's settings even if a child needs a resource first.
use super::{cite, graphics};
use crate::ast::{Document, NodeId, Syntax};
use crate::latex_math::{MathMacroMap, parse_newcommands};
use std::cell::OnceCell;
use std::path::{Path, PathBuf};

pub(super) struct Resources<'a> {
    master: &'a Document,
    layouts: Option<PathBuf>,
    citations: OnceCell<(cite::CiteSettings, Option<cite::CiteEngine>)>,
    macros: OnceCell<Option<MathMacroMap>>,
    magick: OnceCell<Option<PathBuf>>,
}

impl<'a> Resources<'a> {
    pub fn new(master: &'a Document, layouts: Option<PathBuf>) -> Self {
        Self {
            master,
            layouts,
            citations: OnceCell::new(),
            macros: OnceCell::new(),
            magick: OnceCell::new(),
        }
    }

    pub fn citations(&self) -> (&cite::CiteSettings, Option<&cite::CiteEngine>) {
        let (settings, engine) = self.citations.get_or_init(|| {
            let settings = cite::document_cite_settings(self.master);
            let engine = cite::load_cite_engine(self.layouts.as_deref(), &settings.engine);
            (settings, engine)
        });
        (settings, engine.as_ref())
    }

    pub fn magick(&self) -> Option<&Path> {
        self.magick
            .get_or_init(|| graphics::find_magick(self.layouts.as_deref()))
            .as_deref()
    }

    pub fn math_macros(&self) -> Option<&MathMacroMap> {
        self.macros
            .get_or_init(|| {
                let header = crate::tracked_changes::get_header(self.master)?;
                let preamble = self.master.children(header).iter().copied().find(|&id| {
                    matches!(
                        self.master.kind(id),
                        Syntax::Block {
                            tag: "preamble",
                            ..
                        }
                    )
                })?;
                let mut text = String::new();
                collect_text(self.master, preamble, &mut text);
                let commands = parse_newcommands(&text);
                (!commands.is_empty()).then_some(commands)
            })
            .as_ref()
    }
}

fn collect_text(ast: &Document, id: NodeId, out: &mut String) {
    match ast.kind(id) {
        Syntax::Text(text) => {
            // The end of a saved preamble line also ends a TeX comment.
            out.push_str(text);
            out.push('\n');
        }
        _ => {
            for &c in ast.children(id) {
                collect_text(ast, c, out);
            }
        }
    }
}
