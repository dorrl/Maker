use std::{
    fmt::{self, Write},
    io,
    ops::Range,
};

use serde_json::value::RawValue;
use yaml_rust2::{
    parser::{Event, Parser, Tag},
    scanner::{Marker, TScalarStyle},
};

use crate::text::{Color, Language};

pub(super) const MAX_INPUT: usize = 8 * 1024 * 1024;
pub(super) const MAX_OUTPUT: usize = 24 * 1024 * 1024;
const MAX_DEPTH: usize = 128;
pub(super) const MAX_NODES: usize = 200_000;

pub(super) struct Model {
    pub pretty: Option<String>,
    pub entries: Vec<Entry>,
    pub roots: Vec<usize>,
}

pub(super) struct Entry {
    pub key: String,
    pub value: String,
    pub color: Color,
    pub depth: usize,
    pub parent: Option<usize>,
    pub end: usize,
    pub edit: Option<Edit>,
}

pub(super) enum Edit {
    Json(Range<usize>),
    Yaml(Range<usize>),
    Xml {
        range: Range<usize>,
        value: String,
        attribute: bool,
    },
    Html {
        node: ego_tree::NodeId,
        attribute: Option<usize>,
        value: String,
    },
}

impl Edit {
    pub fn input<'a>(&'a self, source: &'a str) -> &'a str {
        match self {
            Self::Json(range) | Self::Yaml(range) => &source[range.clone()],
            Self::Xml { value, .. } | Self::Html { value, .. } => value,
        }
    }

    pub fn apply(&self, source: &str, input: &str) -> io::Result<String> {
        let (range, replacement) = match self {
            Self::Json(range) => {
                let value = serde_json::from_str::<&RawValue>(input).map_err(io::Error::other)?;
                (range, value.get().to_owned())
            }
            Self::Yaml(range) => {
                let input = input.trim();
                let docs = read_yaml(input)?;
                let [doc] = docs.as_slice() else {
                    return Err(invalid(crate::i18n::text("data.edit.scalar")));
                };
                if !matches!(&doc.root.value, Value::Scalar(_, _))
                    || !doc.root.decoration.is_empty()
                    || input.contains(['\r', '\n'])
                    || (quoted_end(input) != Some(input.len())
                        && (input.contains([',', '[', ']', '{', '}', '#'])
                            || input.starts_with(['*', '|', '>'])))
                {
                    return Err(invalid(crate::i18n::text("data.edit.scalar")));
                }
                (range, input.to_owned())
            }
            Self::Xml {
                range, attribute, ..
            } => {
                let mut escaped = String::with_capacity(input.len());
                for ch in input.chars() {
                    match ch {
                        '&' => escaped.push_str("&amp;"),
                        '<' => escaped.push_str("&lt;"),
                        '>' => escaped.push_str("&gt;"),
                        '"' if *attribute => escaped.push_str("&quot;"),
                        '\'' if *attribute => escaped.push_str("&apos;"),
                        '\n' if *attribute => escaped.push_str("&#10;"),
                        '\t' if *attribute => escaped.push_str("&#9;"),
                        _ => escaped.push(ch),
                    }
                }
                (range, escaped)
            }
            Self::Html {
                node, attribute, ..
            } => {
                return super::markup::edit_html(source, *node, *attribute, input);
            }
        };
        let mut result = source.to_owned();
        result.replace_range(range.clone(), &replacement);
        Ok(result)
    }
}

impl Entry {
    pub fn expandable(&self, index: usize) -> bool {
        self.end > index + 1
    }
}

struct ParsedDocument<'a> {
    root: Node,
    version: Option<&'a str>,
}

struct Node {
    value: Value,
    decoration: String,
    edit: Option<Edit>,
}

enum Value {
    Scalar(String, Color),
    Seq(Vec<Node>),
    Map(Vec<(Node, Node)>),
}

impl Node {
    fn plain(value: &str, color: Color) -> Self {
        Self {
            value: Value::Scalar(value.to_owned(), color),
            decoration: String::new(),
            edit: None,
        }
    }

    fn container(value: Value) -> Self {
        Self {
            value,
            decoration: String::new(),
            edit: None,
        }
    }

    fn compound(&self) -> bool {
        match &self.value {
            Value::Seq(children) => !children.is_empty(),
            Value::Map(children) => !children.is_empty(),
            Value::Scalar(..) => false,
        }
    }
}

pub(super) fn parse(code: &str, language: Language) -> io::Result<Model> {
    if code.len() > MAX_INPUT {
        return Err(io::Error::other(crate::i18n::text("data.max_input")));
    }
    if matches!(language, Language::Html | Language::Xml) {
        return super::markup::parse(code, language);
    }
    let docs = if language == Language::Json {
        serde_json::from_str::<&RawValue>(code).map_err(io::Error::other)?;
        let mut reader = Json {
            rest: code,
            count: 0,
            len: code.len(),
        };
        vec![ParsedDocument {
            root: reader.node(0)?,
            version: None,
        }]
    } else {
        read_yaml(code)?
    };
    let mut output = Output::default();
    let pretty = print_documents(&mut output, &docs, language == Language::Json)
        .is_ok()
        .then_some(output.0);
    let mut entries = Vec::new();
    let mut roots = Vec::new();
    let documents = docs.len();
    for (index, doc) in docs.into_iter().enumerate() {
        roots.push(entries.len());
        let key = if documents > 1 {
            crate::i18n::message("ui.document", &[(index + 1).to_string()])
        } else {
            String::new()
        };
        flatten(&mut entries, doc.root, key, 0, None);
    }
    Ok(Model {
        pretty,
        entries,
        roots,
    })
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub(super) fn check_budget(count: &mut usize, depth: usize) -> io::Result<()> {
    *count += 1;
    if *count > MAX_NODES || depth >= MAX_DEPTH {
        return Err(io::Error::other(crate::i18n::text("data.max_structure")));
    }
    Ok(())
}

fn scalar_color(text: &str) -> Color {
    if text.starts_with(['"', '\'']) {
        Color::String
    } else if text.starts_with(|ch: char| ch.is_ascii_digit() || ch == '-') {
        Color::Number
    } else {
        Color::Literal
    }
}

struct Json<'a> {
    rest: &'a str,
    count: usize,
    len: usize,
}

impl<'a> Json<'a> {
    fn take(&mut self, delimiter: char) -> bool {
        if let Some(rest) = self.rest.trim_start().strip_prefix(delimiter) {
            self.rest = rest;
            true
        } else {
            false
        }
    }

    fn string(&mut self) -> io::Result<&'a str> {
        let text = self.rest.trim_start();
        if !text.starts_with('"') {
            return Err(invalid(crate::i18n::text("data.json.expected_string")));
        }
        let mut escaped = false;
        for (index, byte) in text.bytes().enumerate().skip(1) {
            if !escaped && byte == b'"' {
                self.rest = &text[index + 1..];
                return Ok(&text[..index + 1]);
            }
            escaped = !escaped && byte == b'\\';
        }
        Err(invalid(crate::i18n::text("data.json.unclosed_string")))
    }

    fn node(&mut self, depth: usize) -> io::Result<Node> {
        check_budget(&mut self.count, depth)?;
        let start = self.len - self.rest.trim_start().len();
        let mut node = if self.take('{') {
            let mut entries = Vec::new();
            if !self.take('}') {
                loop {
                    let key = Node::plain(self.string()?, Color::String);
                    if !self.take(':') {
                        return Err(invalid(crate::i18n::text("data.json.expected_colon")));
                    }
                    entries.push((key, self.node(depth + 1)?));
                    if self.take('}') {
                        break;
                    }
                    if !self.take(',') {
                        return Err(invalid(crate::i18n::text("data.json.expected_comma")));
                    }
                }
            }
            Node::container(Value::Map(entries))
        } else if self.take('[') {
            let mut entries = Vec::new();
            if !self.take(']') {
                loop {
                    entries.push(self.node(depth + 1)?);
                    if self.take(']') {
                        break;
                    }
                    if !self.take(',') {
                        return Err(invalid(crate::i18n::text("data.json.expected_comma")));
                    }
                }
            }
            Node::container(Value::Seq(entries))
        } else {
            let text = self.rest.trim_start();
            let token = if text.starts_with('"') {
                self.string()?
            } else {
                let end = text
                    .find(|ch: char| ch.is_ascii_whitespace() || matches!(ch, ',' | '}' | ']'))
                    .unwrap_or(text.len());
                self.rest = &text[end..];
                &text[..end]
            };
            if token.is_empty() {
                return Err(invalid(crate::i18n::text("data.json.expected_value")));
            }
            Node::plain(token, scalar_color(token))
        };
        node.edit = Some(Edit::Json(start..self.len - self.rest.len()));
        Ok(node)
    }
}

fn read_yaml(code: &str) -> io::Result<Vec<ParsedDocument<'_>>> {
    let offsets = (!code.is_ascii()).then(|| {
        code.char_indices()
            .map(|(byte, _)| byte)
            .collect::<Vec<_>>()
    });
    let mut reader = Parser::new_from_str(code);
    let mut count = 0;
    yaml_event(&mut reader, Event::StreamStart)?;
    let mut docs = Vec::new();
    let mut lines = code.lines().enumerate().peekable();
    loop {
        match reader.next_token().map_err(io::Error::other)? {
            (Event::StreamEnd, _) => return Ok(docs),
            (Event::DocumentStart, marker) => {
                let mut version = None;
                while lines
                    .peek()
                    .is_some_and(|(index, _)| *index + 1 < marker.line())
                {
                    let (_, line) = lines.next().unwrap();
                    if let Some(tail) = line.strip_prefix("%YAML")
                        && tail.starts_with(char::is_whitespace)
                    {
                        version = tail.split_ascii_whitespace().next();
                    }
                }
                let event = next_yaml(&mut reader)?;
                let root = yaml_node(&mut reader, event, 0, &mut count, code, offsets.as_deref())?;
                docs.push(ParsedDocument { root, version });
                yaml_event(&mut reader, Event::DocumentEnd)?;
            }
            _ => return Err(invalid(crate::i18n::text("data.yaml.expected_document"))),
        }
    }
}

fn next_yaml<T: Iterator<Item = char>>(parser: &mut Parser<T>) -> io::Result<(Event, Marker)> {
    parser.next_token().map_err(io::Error::other)
}

fn yaml_event<T: Iterator<Item = char>>(parser: &mut Parser<T>, expected: Event) -> io::Result<()> {
    if next_yaml(parser)?.0 == expected {
        Ok(())
    } else {
        Err(invalid(crate::i18n::text("data.yaml.unexpected_event")))
    }
}

fn decorated(anchor: usize, tag: Option<Tag>) -> String {
    let mut value = String::new();
    if let Some(tag) = tag {
        if tag.handle == "!" {
            value.push('!');
            value.push_str(&tag.suffix);
        } else if tag.handle.is_empty() && tag.suffix == "!" {
            value.push('!');
        } else {
            write!(value, "!<{}{}>", tag.handle, tag.suffix).unwrap();
        }
        value.push(' ');
    }
    if anchor != 0 {
        write!(value, "&a{anchor} ").unwrap();
    }
    value
}

fn yaml_node<T: Iterator<Item = char>>(
    parser: &mut Parser<T>,
    (event, marker): (Event, Marker),
    depth: usize,
    count: &mut usize,
    code: &str,
    offsets: Option<&[usize]>,
) -> io::Result<Node> {
    check_budget(count, depth)?;
    let mut edit = None;
    let (value, anchor, tag) = match event {
        Event::Alias(anchor) => return Ok(Node::plain(&format!("*a{anchor}"), Color::Property)),
        Event::Scalar(text, style, anchor, tag) => {
            let start = offsets.map_or(Some(marker.index()), |bytes| {
                bytes.get(marker.index()).copied()
            });
            if let Some(start) = start
                && let Some(rest) = code.get(start..)
            {
                let len = match style {
                    TScalarStyle::Plain if !text.is_empty() && rest.starts_with(&text) => {
                        Some(text.len())
                    }
                    TScalarStyle::SingleQuoted | TScalarStyle::DoubleQuoted => quoted_end(rest),
                    _ => None,
                };
                edit = len.map(|len| Edit::Yaml(start..start + len));
            }
            let plain = style == TScalarStyle::Plain;
            let value = if !plain {
                serde_json::to_string(&text).map_err(io::Error::other)?
            } else if text.is_empty() {
                "null".to_owned()
            } else {
                text
            };
            let color = if plain {
                scalar_color(&value)
            } else {
                Color::String
            };
            (Value::Scalar(value, color), anchor, tag)
        }
        Event::SequenceStart(anchor, tag) => {
            let mut nodes = Vec::new();
            loop {
                let event = next_yaml(parser)?;
                if event.0 == Event::SequenceEnd {
                    break;
                }
                nodes.push(yaml_node(parser, event, depth + 1, count, code, offsets)?);
            }
            (Value::Seq(nodes), anchor, tag)
        }
        Event::MappingStart(anchor, tag) => {
            let mut nodes = Vec::new();
            loop {
                let event = next_yaml(parser)?;
                if event.0 == Event::MappingEnd {
                    break;
                }
                let key = yaml_node(parser, event, depth + 1, count, code, offsets)?;
                let event = next_yaml(parser)?;
                let value = yaml_node(parser, event, depth + 1, count, code, offsets)?;
                nodes.push((key, value));
            }
            (Value::Map(nodes), anchor, tag)
        }
        _ => return Err(invalid(crate::i18n::text("data.yaml.expected_value"))),
    };
    Ok(Node {
        value,
        decoration: decorated(anchor, tag),
        edit,
    })
}

fn quoted_end(text: &str) -> Option<usize> {
    let mut bytes = text.bytes().enumerate().peekable();
    let (_, quote @ (b'\'' | b'"')) = bytes.next()? else {
        return None;
    };
    while let Some((index, byte)) = bytes.next() {
        if quote == b'"' && byte == b'\\' {
            bytes.next();
        } else if byte == quote {
            if quote == b'\'' && bytes.peek().is_some_and(|(_, next)| *next == quote) {
                bytes.next();
            } else {
                return Some(index + 1);
            }
        }
    }
    None
}

#[derive(Default)]
pub(super) struct Output(pub(super) String);

impl Write for Output {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if self.0.len() + text.len() > MAX_OUTPUT {
            return Err(fmt::Error);
        }
        self.0.push_str(text);
        Ok(())
    }
}

pub(super) fn indent(out: &mut Output, depth: usize) -> fmt::Result {
    const SPACES: &str = "                                                                ";
    let mut remaining = depth * 2;
    while remaining >= SPACES.len() {
        out.write_str(SPACES)?;
        remaining -= SPACES.len();
    }
    out.write_str(&SPACES[..remaining])
}

fn print_documents(out: &mut Output, docs: &[ParsedDocument<'_>], json: bool) -> fmt::Result {
    for (index, document) in docs.iter().enumerate() {
        let doc = &document.root;
        let separator = docs.len() > 1 || document.version.is_some();
        if let Some(version) = document.version {
            if index > 0 {
                out.write_str("...\n")?;
            }
            writeln!(out, "%YAML {version}")?;
        }
        if json {
            flow(out, doc, Some(0))?;
            out.write_char('\n')?;
        } else if doc.compound() {
            if !doc.decoration.is_empty() {
                writeln!(out, "--- {}", doc.decoration.trim_end())?;
            } else if separator {
                out.write_str("---\n")?;
            }
            block(out, doc, 0)?;
        } else {
            if separator {
                out.write_str("--- ")?;
            }
            yaml_leaf(out, doc)?;
            out.write_char('\n')?;
        }
    }
    Ok(())
}

fn flow(out: &mut Output, doc: &Node, depth: Option<usize>) -> fmt::Result {
    out.write_str(&doc.decoration)?;
    let divider = |out: &mut Output, index| {
        if index > 0 {
            out.write_char(',')?;
        }
        if let Some(depth) = depth {
            out.write_char('\n')?;
            indent(out, depth + 1)?;
        } else if index > 0 {
            out.write_char(' ')?;
        }
        Ok(())
    };
    let next = depth.map(|depth| depth + 1);
    let (close, count) = match &doc.value {
        Value::Scalar(value, _) => return out.write_str(value),
        Value::Seq(children) => {
            out.write_char('[')?;
            for (index, value) in children.iter().enumerate() {
                divider(out, index)?;
                flow(out, value, next)?;
            }
            (']', children.len())
        }
        Value::Map(children) => {
            out.write_char('{')?;
            for (index, (key, value)) in children.iter().enumerate() {
                divider(out, index)?;
                if depth.is_none() && key.compound() {
                    out.write_str("? ")?;
                }
                flow(out, key, next)?;
                out.write_str(": ")?;
                flow(out, value, next)?;
            }
            ('}', children.len())
        }
    };
    if count != 0
        && let Some(depth) = depth
    {
        out.write_char('\n')?;
        indent(out, depth)?;
    }
    out.write_char(close)
}

fn yaml_leaf(out: &mut Output, node: &Node) -> fmt::Result {
    out.write_str(&node.decoration)?;
    match &node.value {
        Value::Scalar(text, _) => out.write_str(text),
        Value::Map(_) => out.write_str("{}"),
        Value::Seq(_) => out.write_str("[]"),
    }
}

fn block_value(out: &mut Output, node: &Node, depth: usize) -> fmt::Result {
    if node.compound() {
        if !node.decoration.is_empty() {
            write!(out, " {}", node.decoration.trim_end())?;
        }
        out.write_char('\n')?;
        block(out, node, depth + 1)
    } else {
        out.write_char(' ')?;
        yaml_leaf(out, node)?;
        out.write_char('\n')
    }
}

fn block(out: &mut Output, node: &Node, depth: usize) -> fmt::Result {
    match &node.value {
        Value::Seq(children) => {
            for value in children {
                indent(out, depth)?;
                out.write_char('-')?;
                block_value(out, value, depth)?;
            }
        }
        Value::Map(children) => {
            for (key, value) in children {
                indent(out, depth)?;
                if key.compound() || !key.decoration.is_empty() {
                    out.write_char('?')?;
                    block_value(out, key, depth)?;
                    indent(out, depth)?;
                } else {
                    yaml_leaf(out, key)?;
                }
                out.write_char(':')?;
                block_value(out, value, depth)?;
            }
        }
        Value::Scalar(..) => return Err(fmt::Error),
    }
    Ok(())
}

pub(super) fn preview(text: &str, limit: usize) -> String {
    let mut text = text.chars();
    let mut result: String = text
        .by_ref()
        .take(limit)
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    if text.next().is_some() {
        result.push('…');
    }
    result
}

fn key_label(key: &Node) -> String {
    if let Value::Scalar(text, _) = &key.value {
        let decoded = if text.starts_with('"') {
            serde_json::from_str::<String>(text).ok()
        } else {
            None
        };
        let text = decoded.as_deref().unwrap_or(text);
        if text.is_empty() {
            "\"\"".to_owned()
        } else {
            preview(text, 128)
        }
    } else {
        let mut text = Output::default();
        if flow(&mut text, key, None).is_ok() {
            preview(&text.0, 128)
        } else {
            "…".to_owned()
        }
    }
}

fn flatten(entries: &mut Vec<Entry>, node: Node, key: String, depth: usize, parent: Option<usize>) {
    let id = entries.len();
    let (value, color) = match &node.value {
        Value::Scalar(value, color) => (preview(value, 512), *color),
        Value::Seq(children) => (format!("[{}]", children.len()), Color::Bracket(0)),
        Value::Map(children) => (format!("{{{}}}", children.len()), Color::Bracket(0)),
    };
    entries.push(Entry {
        key,
        value: format!("{}{value}", node.decoration),
        color,
        depth,
        parent,
        end: 0,
        edit: node.edit,
    });
    match node.value {
        Value::Seq(children) => {
            for (index, value) in children.into_iter().enumerate() {
                flatten(entries, value, index.to_string(), depth + 1, Some(id));
            }
        }
        Value::Map(children) => {
            for (key, value) in children {
                flatten(entries, value, key_label(&key), depth + 1, Some(id));
            }
        }
        Value::Scalar(..) => {}
    }
    entries[id].end = entries.len();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_edits_patch_the_selected_json_and_yaml_values() {
        let json = "{ \"같음\": 1e2, \"같음\": [false, null] }";
        let data = parse(json, Language::Json).unwrap();
        let edit = data.entries[2].edit.as_ref().unwrap();
        assert_eq!(edit.input(json), "[false, null]");
        assert!(edit.apply(json, "]").is_err());
        assert_eq!(
            edit.apply(json, r#"{"nest": 3}"#).unwrap(),
            "{ \"같음\": 1e2, \"같음\": {\"nest\": 3} }",
        );
        let yaml = "# 설명\r\n이름: 'it''s' # keep me\r\nage: &ref 21\r\ncopy: *ref\r\n";
        let data = parse(yaml, Language::Yaml).unwrap();
        let name = data.entries[1].edit.as_ref().unwrap();
        assert_eq!(name.input(yaml), "'it''s'");
        assert!(name.apply(yaml, "word, another").is_err());
        assert_eq!(
            name.apply(yaml, "\"값\"").unwrap(),
            yaml.replace("'it''s'", "\"값\"")
        );
        let age = data.entries[2].edit.as_ref().unwrap();
        assert_eq!(age.apply(yaml, "42").unwrap(), yaml.replace("21", "42"));
    }

    #[test]
    fn json_pretty_preserves_order_duplicates_and_number_spelling() {
        let model = parse(
            r#"{"z":1e-11,"a":[true,{"한글":"x\n"}],"a":12345678901234567890123456789}"#,
            Language::Json,
        )
        .unwrap();
        let pretty = model.pretty.unwrap();
        assert!(pretty.contains("\"z\": 1e-11,\n  \"a\": ["));
        assert_eq!(pretty.matches("\"a\":").count(), 2);
        assert!(pretty.contains("12345678901234567890123456789"));
        assert_eq!(model.entries[1].key, "z");
        assert_eq!(model.entries[2].end, 6);
        assert!(parse("{\"bad\": [1,]}", Language::Json).is_err());
    }

    #[test]
    fn yaml_pretty_preserves_multiple_documents_nested_arrays_and_alias_relationships() {
        let source = "---\ncommon: &c\n  - {enabled: true, message: 'hi'}\ncopy: *c\n---\nroot:\n  ? [one, two]\n  : |\n    hello\n";
        let model = parse(source, Language::Yaml).unwrap();
        assert_eq!(model.roots.len(), 2);
        assert!(model.entries.iter().any(|e| e.value == "*a1"));
        let pretty = model.pretty.unwrap();
        assert!(pretty.contains("common: &a1\n  -\n    enabled: true"));
        assert!(pretty.contains("copy: *a1"));
        let round_trip = parse(&pretty, Language::Yaml).unwrap();
        assert_eq!(round_trip.roots, model.roots);
        assert!(round_trip.entries.iter().any(|e| e.value == "\"hello\\n\""));
        assert!(parse("broken: [1,\n", Language::Yaml).is_err());
    }
    #[test]
    fn yaml_pretty_keeps_version_directives_and_non_specific_tags() {
        let source = "%YAML 1.1\n---\nflag: on\ntext: ! plain\n...\n%YAML 1.2\n---\nflag: off\n";
        let model = parse(source, Language::Yaml).unwrap();
        let pretty = model.pretty.unwrap();
        assert!(pretty.starts_with("%YAML 1.1\n---\nflag: on\ntext: ! plain\n"));
        assert!(pretty.contains("...\n%YAML 1.2\n---\nflag: off"));
        assert!(parse(&pretty, Language::Yaml).is_ok());
    }
}
