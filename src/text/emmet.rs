use std::fmt::Write;

const MAX_EXPANSION: usize = 64 * 1024;

pub(crate) fn common_tag(name: &str) -> bool {
    [
        "a",
        "article",
        "aside",
        "audio",
        "b",
        "blockquote",
        "body",
        "br",
        "button",
        "canvas",
        "caption",
        "code",
        "dd",
        "details",
        "dialog",
        "div",
        "dl",
        "dt",
        "em",
        "fieldset",
        "figure",
        "footer",
        "form",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "head",
        "header",
        "hr",
        "html",
        "i",
        "iframe",
        "img",
        "input",
        "label",
        "legend",
        "li",
        "link",
        "main",
        "meta",
        "nav",
        "ol",
        "option",
        "p",
        "picture",
        "pre",
        "script",
        "section",
        "select",
        "small",
        "source",
        "span",
        "strong",
        "style",
        "summary",
        "svg",
        "table",
        "tbody",
        "td",
        "template",
        "textarea",
        "th",
        "thead",
        "time",
        "title",
        "tr",
        "ul",
        "video",
    ]
    .iter()
    .any(|tag| name.eq_ignore_ascii_case(tag))
}

pub(crate) struct Expansion {
    pub start: usize,
    pub html: String,
    pub caret: usize,
}

struct Element<'a> {
    name: &'a str,
    stylesheet: bool,
    id: Option<&'a str>,
    classes: Vec<&'a str>,
    count: usize,
    children: Vec<Element<'a>>,
}

impl<'a> Element<'a> {
    fn parse(input: &'a str) -> Option<Self> {
        let (element, count) = match input.trim().rsplit_once('*') {
            Some((element, count)) => (element.trim_end(), count.trim().parse().ok()?),
            None => (input.trim(), 1),
        };
        if count == 0 || count >= MAX_EXPANSION {
            return None;
        }
        let name_end = element.find(['.', '#']).unwrap_or(element.len());
        let name = &element[..name_end];
        let stylesheet = name == "link:css";
        let name = match name {
            "link:css" => "link",
            "" if name_end < element.len() => "div",
            name => name,
        };
        if !name.starts_with(|ch: char| ch.is_ascii_alphabetic())
            || !name
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == b'-')
        {
            return None;
        }
        let mut id = None;
        let mut classes = Vec::new();
        let mut suffix = &element[name_end..];
        while !suffix.is_empty() {
            let end = suffix[1..]
                .find(['.', '#'])
                .map_or(suffix.len(), |at| at + 1);
            let name = &suffix[1..end];
            if name.is_empty()
                || !name
                    .chars()
                    .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_'))
            {
                return None;
            }
            if suffix.starts_with('.') {
                classes.push(name);
            } else if id.replace(name).is_some() {
                return None;
            }
            suffix = &suffix[end..];
        }
        Some(Self {
            name,
            stylesheet,
            id,
            classes,
            count,
            children: Vec::new(),
        })
    }

    fn is_void(&self) -> bool {
        [
            "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param",
            "source", "track", "wbr",
        ]
        .iter()
        .any(|tag| self.name.eq_ignore_ascii_case(tag))
    }
}

struct Writer<'a> {
    indentation: &'a str,
    unit: &'a str,
    html: String,
    caret: Option<usize>,
}

impl Writer<'_> {
    fn next_line(&mut self, depth: usize) {
        self.html.push('\n');
        self.html.push_str(self.indentation);
        for _ in 0..depth {
            self.html.push_str(self.unit);
        }
    }

    fn emit(&mut self, elements: &[Element<'_>], depth: usize) -> Option<()> {
        for node in elements {
            for _ in 0..node.count {
                if !self.html.is_empty() {
                    self.next_line(depth);
                }
                write!(&mut self.html, "<{}", node.name).ok()?;
                if let Some(id) = node.id {
                    write!(&mut self.html, " id=\"{id}\"").ok()?;
                }
                if !node.classes.is_empty() {
                    write!(&mut self.html, " class=\"{}\"", node.classes.join(" ")).ok()?;
                }
                if node.stylesheet {
                    self.html.push_str(" rel=\"stylesheet\" href=\"style.css\"");
                } else if node.name.eq_ignore_ascii_case("a") {
                    self.html.push_str(" href=\"\"");
                } else if node.name.eq_ignore_ascii_case("img") {
                    self.html.push_str(" src=\"\" alt=\"\"");
                } else if node.name.eq_ignore_ascii_case("input") {
                    self.html.push_str(" type=\"text\"");
                }
                self.html.push('>');
                if self.html.len() > MAX_EXPANSION {
                    return None;
                }
                if !node.is_void() {
                    if node.children.is_empty() {
                        self.caret.get_or_insert(self.html.len());
                    } else {
                        self.emit(&node.children, depth + 1)?;
                        self.next_line(depth);
                    }
                    write!(&mut self.html, "</{}>", node.name).ok()?;
                }
            }
        }
        (self.html.len() <= MAX_EXPANSION).then_some(())
    }

    fn document(&mut self) {
        self.html.push_str("<!DOCTYPE html>");
        for (depth, line) in [
            (0, "<html lang=\"en\">"),
            (1, "<head>"),
            (2, "<meta charset=\"UTF-8\">"),
            (
                2,
                "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">",
            ),
            (2, "<title>Document</title>"),
            (1, "</head>"),
            (1, "<body>"),
            (2, ""),
            (1, "</body>"),
            (0, "</html>"),
        ] {
            self.next_line(depth);
            self.html.push_str(line);
            if line.is_empty() {
                self.caret = Some(self.html.len());
            }
        }
    }
}

fn layer(input: &str) -> Option<Vec<Element<'_>>> {
    input.split('+').map(Element::parse).collect()
}

pub(crate) fn expand(line: &str, unit: &str) -> Option<Expansion> {
    let indentation_end = line.len() - line.trim_start_matches([' ', '\t']).len();
    let indentation = &line[..indentation_end];
    let mut after_markup = indentation_end;
    if let Some(tag) = line.rfind('<') {
        if line[tag..].starts_with("<!--") {
            return None;
        }
        // Skip the last actual tag, keeping any child operators in its suffix.
        let mut quote = None;
        after_markup = line[tag..].char_indices().find_map(|(at, ch)| {
            match quote {
                Some(active) if ch == active => quote = None,
                None if matches!(ch, '\'' | '"') => quote = Some(ch),
                None if ch == '>' => return Some(tag + at + 1),
                _ => {}
            }
            None
        })?;
    }
    let suffix = &line[after_markup..];
    let abbreviation = suffix.trim_start_matches([' ', '\t']);
    let start = line.len() - abbreviation.len();
    if abbreviation.is_empty() || abbreviation.len() > 2048 {
        return None;
    }
    let mut output = Writer {
        indentation,
        unit,
        html: String::new(),
        caret: None,
    };
    if abbreviation == "!" && after_markup == indentation_end {
        output.document();
    } else {
        let mut levels = abbreviation.split('>');
        let mut roots = layer(levels.next()?)?;
        let mut parent = roots.last_mut()?;
        for (depth, level) in levels.enumerate() {
            if depth >= 32 || parent.is_void() {
                return None;
            }
            parent.children = layer(level)?;
            parent = parent.children.last_mut()?;
        }
        output.emit(&roots, 0)?;
    }
    Some(Expansion {
        start,
        caret: output.caret.unwrap_or(output.html.len()),
        html: output.html,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_requested_html_forms_and_keeps_a_useful_cursor() {
        for (short, expected) in [
            ("p", "<p></p>"),
            ("p*2", "<p></p>\n<p></p>"),
            ("div > p", "<div>\n  <p></p>\n</div>"),
            ("header+main", "<header></header>\n<main></main>"),
            (
                "section.카드#main",
                "<section id=\"main\" class=\"카드\"></section>",
            ),
            ("link:css", "<link rel=\"stylesheet\" href=\"style.css\">"),
        ] {
            assert_eq!(expand(short, "  ").unwrap().html, expected);
        }
        let list = expand("  <main>ul>li*3>a", "  ").unwrap();
        assert_eq!(list.start, "  <main>".len());
        assert_eq!(list.html.matches("<li>").count(), 3);
        assert_eq!(list.html.matches("<a href=\"\">").count(), 3);
        assert_eq!(&list.html[list.caret..list.caret + 4], "</a>");
        let document = expand("  !", "  ").unwrap();
        assert!(document.html.starts_with("<!DOCTYPE html>"));
        assert!(document.html[..document.caret].ends_with("\n      "));
        assert!(expand("<div attr=\"a>b", "  ").is_none());
        assert!(expand("ul*10000>li*10000", "  ").is_none());
    }
}
