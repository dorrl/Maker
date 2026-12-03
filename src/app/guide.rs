use super::*;
use std::fmt::Write;

pub(super) fn supported(language: Language) -> bool {
    matches!(language, Language::Rust | Language::C | Language::CSharp)
}

fn reference_character(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | ':' | '.')
}

fn reference_at(source: &str, cursor: usize) -> &str {
    let start = source[..cursor]
        .char_indices()
        .rev()
        .find(|&(_, ch)| !reference_character(ch))
        .map_or(0, |(at, ch)| at + ch.len_utf8());
    let end = source[cursor..]
        .find(|ch| !reference_character(ch))
        .map_or(source.len(), |at| cursor + at);
    source[start..end].trim_matches(['.', ':'])
}

fn for_url(query: &str) -> String {
    let mut encoded = String::new();
    for byte in query.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-' | b'~') {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn reference_url(language: Language, path: Option<&Path>, query: &str) -> String {
    let cpp = path.and_then(build::c_source).is_some_and(|(cpp, _)| cpp);
    let reference = match language {
        Language::Rust => "https://doc.rust-lang.org/std/",
        Language::C if cpp => "https://learn.microsoft.com/cpp/standard-library/",
        Language::C => {
            "https://learn.microsoft.com/cpp/c-runtime-library/c-run-time-library-reference"
        }
        Language::CSharp => "https://learn.microsoft.com/dotnet/csharp/",
        _ => unreachable!("guide language"),
    };
    if query.is_empty() {
        return reference.to_owned();
    }
    match language {
        Language::Rust => {
            if let Some((name, item)) = query.split_once("::")
                && !item.is_empty()
                && name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                && name
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
                && !matches!(name, "std" | "core" | "alloc" | "crate" | "self" | "super")
            {
                format!(
                    "https://docs.rs/{name}/latest/{name}/?search={}",
                    for_url(item)
                )
            } else {
                format!("{reference}?search={}", for_url(query))
            }
        }
        Language::C | Language::CSharp => {
            let section = match language {
                Language::CSharp => ".NET C#",
                Language::C if cpp => "C++ standard library",
                _ => "C runtime",
            };
            format!(
                "https://learn.microsoft.com/search/?terms={}",
                for_url(&format!("{section} {query}"))
            )
        }
        _ => unreachable!("guide language"),
    }
}

impl App {
    pub(super) fn show_language_guide(&self, index: usize) -> io::Result<()> {
        let doc = &self.documents[index];
        if !supported(doc.language) || doc.is_preview() {
            return Ok(());
        }
        let editor = doc.editor;
        let Selection { start, end } = selection(editor);
        let size = editor_size(editor);
        let local = size <= HIGHLIGHT_LIMIT;
        let origin = if local {
            0
        } else {
            start.saturating_sub(128).max(0)
        };
        let source = if local {
            editor_text(editor)
        } else {
            editor_range(editor, origin, (start + 128).min(size as i32))
        };
        let cursor = text::byte_offset(&source, start - origin);
        let query = if origin == 0 && end > start && end - start <= 128 {
            let end = text::byte_offset(&source, end);
            source
                .get(cursor..end)
                .map(str::trim)
                .filter(|value| !value.is_empty() && value.chars().all(reference_character))
                .unwrap_or_else(|| reference_at(&source, cursor))
        } else {
            reference_at(&source, cursor)
        };
        let query: String = query.chars().take(128).collect();
        let url = reference_url(doc.language, doc.path.as_deref(), &query);
        if local
            && !query.is_empty()
            && let Some(context) = text::symbols::declaration_at(&source, cursor, doc.language)
        {
            let declaration: String = context.chars().take(1400).collect();
            let text = format!(
                "{} · {query}\n\n{declaration}",
                i18n::text("build.guide.local")
            );
            if !ui::guide_prompt(self.window, &text) {
                return Ok(());
            }
        }
        shell_open(self.window, OsStr::new(&url))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_up_qualified_calls_and_crate_documentation() {
        let code = "Console.WriteLine(42)";
        assert_eq!(reference_at(code, 10), "Console.WriteLine");
        assert!(
            reference_url(Language::CSharp, None, reference_at(code, 10))
                .ends_with("terms=.NET%20C%23%20Console.WriteLine")
        );
        assert!(
            reference_url(Language::C, Some(Path::new("app.cpp")), "std::vector")
                .ends_with("C%2B%2B%20standard%20library%20std%3A%3Avector")
        );
        assert_eq!(
            reference_url(Language::Rust, None, "serde_json::from_str"),
            "https://docs.rs/serde_json/latest/serde_json/?search=from_str"
        );
        assert!(
            reference_url(Language::Rust, None, "std::fs::read")
                .starts_with("https://doc.rust-lang.org/std/")
        );
    }

    #[test]
    fn shows_a_local_functions_signature_and_documentation() {
        let source = "/// Compute the sum.\nfn total(\n    value: i32,\n) -> i32 { value }\nfn main() { total(1); }";
        let cursor = source.rfind("total").unwrap();
        let declaration = text::symbols::declaration_at(source, cursor, Language::Rust).unwrap();
        assert_eq!(
            declaration,
            "/// Compute the sum.\nfn total(\n    value: i32,\n) -> i32"
        );
    }
}
