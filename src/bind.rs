//! LyX `.bind` loader for Preview Info shortcuts (Deno `bind.ts`).

use crate::inline_inset::unescape_param;
use crate::paths::{TextReadError, dependencies::Dependencies};
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub type ShortcutMap = std::collections::HashMap<String, Vec<String>>;

pub fn format_bind_sequence(portable: &str) -> String {
    portable
        .split_whitespace()
        .filter(|s| !s.is_empty())
        .map(format_bind_key)
        .collect::<Vec<_>>()
        .join(" ")
}

fn format_bind_key(portable: &str) -> String {
    // A modifier letter in the final position is the key itself (C-S-M).
    let (prefix, key) = portable.rsplit_once('-').unwrap_or(("", portable));
    let mut output = String::new();
    for (code, name) in [("C", "Ctrl+"), ("M", "Alt+"), ("S", "Shift+")] {
        if prefix.split('-').any(|part| part == code) {
            output.push_str(name);
        }
    }
    let key = key.strip_prefix("KP_").unwrap_or(key);
    let name = match key {
        "space" => "Space",
        "Next" => "PgDown",
        "Prior" => "PgUp",
        "Escape" => "Esc",
        "BackSpace" => "Backspace",
        "ISO_Left_Tab" => "Backtab",
        "minus" | "Subtract" => "-",
        "plus" | "Add" => "+",
        "asterisk" | "Multiply" => "*",
        "slash" | "Divide" => "/",
        "period" | "Decimal" => ".",
        "backslash" => "\\",
        "quotedbl" => "\"",
        "apostrophe" | "quoteright" => "'",
        "braceleft" => "{",
        "braceright" => "}",
        "bracketleft" => "[",
        "bracketright" => "]",
        "parenleft" => "(",
        "parenright" => ")",
        "less" => "<",
        "greater" => ">",
        "equal" => "=",
        "ampersand" => "&",
        "bar" => "|",
        "underscore" => "_",
        "comma" => ",",
        "colon" => ":",
        "semicolon" => ";",
        "exclam" => "!",
        "question" => "?",
        "numbersign" => "#",
        "at" => "@",
        "percent" => "%",
        "dollar" => "$",
        "asciicircum" => "^",
        "asciitilde" => "~",
        "grave" | "quoteleft" => "`",
        other if other.len() == 1 => {
            output.push(other.as_bytes()[0].to_ascii_uppercase() as char);
            return output;
        }
        other => other,
    };
    output.push_str(name);
    output
}

pub(crate) fn bind_dir_from_layouts(layouts_dir: Option<&Path>) -> Option<PathBuf> {
    layouts_dir.and_then(|d| d.parent()).map(|p| p.join("bind"))
}

pub(crate) fn images_dir_from_layouts(layouts_dir: Option<&Path>) -> Option<PathBuf> {
    layouts_dir
        .and_then(|d| d.parent())
        .map(|p| p.join("images"))
}

// Preserve file diagnostics even for documents without Info insets. Most
// previews never need to parse, format and index the individual bindings.
#[derive(Default)]
pub(crate) struct Bindings {
    commands: String,
    user_start: usize,
    shortcuts: OnceCell<ShortcutMap>,
}

impl Bindings {
    pub fn load(
        system: Option<&Path>,
        user: Option<&Path>,
        inputs: &mut Dependencies,
    ) -> (Self, Vec<String>) {
        let mut input = Self::default();
        let mut warnings = Vec::new();
        let mut visited = HashSet::new();
        for (personal, dir) in [(false, system), (true, user)] {
            if personal {
                input.user_start = input.commands.len();
            }
            let Some(dir) = dir.filter(|dir| inputs.directory(dir)) else {
                continue;
            };
            for file in ["site.bind", "cua.bind", "user.bind"] {
                load_bind_file(
                    &dir.join(file),
                    dir,
                    &mut input.commands,
                    &mut visited,
                    &mut warnings,
                    inputs,
                );
            }
        }
        (input, warnings)
    }

    pub fn shortcuts(&self) -> &ShortcutMap {
        self.shortcuts.get_or_init(|| {
            let (system, user) = self.commands.split_at(self.user_start);
            struct Binding<'a> {
                personal: bool,
                position: usize,
                action: &'a str,
            }
            let mut bindings: HashMap<&str, Binding<'_>> = HashMap::new();
            for (personal, commands) in [(false, system), (true, user)] {
                for (pos, line) in commands.lines().enumerate() {
                    let Some((command, fields)) = line.split_once(char::is_whitespace) else {
                        continue;
                    };
                    let Some((seq, rest)) = quoted_field(fields) else {
                        continue;
                    };
                    let Some((action, _)) = quoted_field(rest) else {
                        continue;
                    };
                    let action = action.trim();
                    if command == "\\unbind" {
                        if bindings.get(seq).is_some_and(|binding| {
                            action.is_empty() || action == "*" || binding.action == action
                        }) {
                            bindings.remove(seq);
                        }
                    } else if command == "\\bind" && !seq.is_empty() && !action.is_empty() {
                        // LyX replaces an existing key in place. A user
                        // override takes priority over the system file.
                        let entry = bindings.entry(seq).or_insert(Binding {
                            personal,
                            position: pos,
                            action,
                        });
                        if personal != entry.personal {
                            entry.personal = personal;
                            entry.position = pos;
                        }
                        entry.action = action;
                    }
                }
            }
            let mut bindings: Vec<_> = bindings.into_iter().collect();
            bindings.sort_unstable_by_key(|(_, binding)| (!binding.personal, binding.position));
            let mut out = ShortcutMap::new();
            for (seq, binding) in bindings {
                let keys = format_bind_sequence(&unescape_param(seq));
                if !keys.is_empty() {
                    push_key(&mut out, &unescape_param(binding.action), &keys);
                }
            }
            out
        })
    }
}

fn load_bind_file(
    file_path: &Path,
    bind_dir: &Path,
    out: &mut String,
    visited: &mut HashSet<PathBuf>,
    warnings: &mut Vec<String>,
    inputs: &mut Dependencies,
) {
    let resolved = std::fs::canonicalize(file_path).unwrap_or_else(|_| file_path.to_path_buf());
    if !visited.insert(resolved) {
        inputs.discard();
        return;
    }
    let name = file_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("bind");
    let text = match inputs.read(file_path) {
        Ok(text) => text,
        Err(TextReadError::NotUtf8) => {
            warnings.push(format!("Bind file '{name}' exists but is not valid UTF-8."));
            return;
        }
        Err(e) if e.is_not_found() => return,
        Err(_) => {
            warnings.push(format!("Could not read bind file '{name}'."));
            return;
        }
    };
    for line in text.lines().map(str::trim_start) {
        if let Some(rest) = line.strip_prefix("\\bind_file") {
            let rest = rest.trim_start();
            let name = if rest.starts_with('"') {
                let Some((name, _)) = quoted_field(rest) else {
                    continue;
                };
                name
            } else {
                rest.split_once(|ch: char| ch.is_whitespace() || ch == '#')
                    .map_or(rest, |(name, _)| name)
            };
            if !name.is_empty() {
                load_bind_file(
                    &bind_dir.join(name),
                    bind_dir,
                    out,
                    visited,
                    warnings,
                    inputs,
                );
            }
            continue;
        }
        if line.starts_with("\\bind") || line.starts_with("\\unbind") {
            out.push_str(line);
            out.push('\n');
        }
    }
}

// A quote or a comment marker in a binding can be typed text, as in
// \bind "C-q" "self-insert \"". Ignore comments only outside fields.
fn quoted_field(input: &str) -> Option<(&str, &str)> {
    let rest = input.trim_start().strip_prefix('"')?;
    let mut chars = rest.char_indices();
    while let Some((index, ch)) = chars.next() {
        match ch {
            '\\' => {
                chars.next()?;
            }
            '"' => return Some((&rest[..index], &rest[index + 1..])),
            _ => {}
        }
    }
    None
}

fn push_key(out: &mut ShortcutMap, lfun: &str, keys: &str) {
    let list = out.entry(lfun.to_string()).or_default();
    if !list.iter().any(|k| k == keys) {
        list.push(keys.to_string());
    }
}

pub fn lookup_shortcut(map: Option<&ShortcutMap>, arg: &str, all: bool) -> Option<String> {
    let map = map?;
    if map.is_empty() || arg.is_empty() {
        return None;
    }
    // KeyMap::findBindings compares the complete request, including arguments.
    let keys = map.get(arg)?;
    if keys.is_empty() {
        return None;
    }
    Some(if all {
        keys.join(", ")
    } else {
        keys[0].clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_bind_sequence_cua() {
        assert_eq!(format_bind_sequence("C-m"), "Ctrl+M");
        assert_eq!(format_bind_sequence("C-S-v"), "Ctrl+Shift+V");
        assert_eq!(format_bind_sequence("M-m m"), "Alt+M M");
        assert_eq!(format_bind_sequence("C-Insert"), "Ctrl+Insert");
    }

    #[test]
    fn lookup_empty() {
        assert_eq!(
            lookup_shortcut(Some(&ShortcutMap::new()), "math-mode", false),
            None
        );
        assert_eq!(lookup_shortcut(None, "math-mode", false), None);
    }

    #[test]
    fn load_and_merge_user_prepends() {
        let system = std::env::temp_dir().join(format!(
            "lq_bind_sys_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let user = std::env::temp_dir().join(format!(
            "lq_bind_user_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&system).unwrap();
        std::fs::create_dir_all(&user).unwrap();
        std::fs::write(
            system.join("cua.bind"),
            "\\bind \"C-m\" \"math-mode\"\n\\bind \"C-n\" \"buffer-new\"\n",
        )
        .unwrap();
        std::fs::write(user.join("cua.bind"), "\\bind \"C-F12\" \"math-mode\"\n").unwrap();
        let (bindings, _) = Bindings::load(Some(&system), None, &mut Dependencies::default());
        let map = bindings.shortcuts();
        assert_eq!(
            lookup_shortcut(Some(map), "buffer-new", false).as_deref(),
            Some("Ctrl+N")
        );
        assert_eq!(
            lookup_shortcut(Some(map), "math-mode", false).as_deref(),
            Some("Ctrl+M")
        );
        let all = lookup_shortcut(Some(map), "math-mode", true).unwrap();
        assert!(all.contains("Ctrl+M"), "{all}");
        let (bindings, _) =
            Bindings::load(Some(&system), Some(&user), &mut Dependencies::default());
        let merged = bindings.shortcuts();
        assert_eq!(
            lookup_shortcut(Some(merged), "math-mode", false).as_deref(),
            Some("Ctrl+F12")
        );
        let all = lookup_shortcut(Some(merged), "math-mode", true).unwrap();
        assert!(all.contains("Ctrl+M"), "{all}");
        let _ = std::fs::remove_dir_all(&system);
        let _ = std::fs::remove_dir_all(&user);
    }
}
