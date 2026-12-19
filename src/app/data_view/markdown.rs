pub(super) mod pictures;

use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use pictures::{Image, Picture};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Parser, Tag, TagEnd};
use std::{cell::Cell, collections::HashMap, fmt::Write};

const LINK_PREFIX: &str = "maker-file:";
pub(in crate::app) const EN_LINK: u32 = 0x070b;
pub(in crate::app) const ENM_LINK: isize = 0x0400_0000;

#[repr(C, packed(4))]
pub(in crate::app) struct LinkNotice {
    pub header: Notify,
    pub message: u32,
    _wparam: usize,
    _lparam: isize,
    range: Selection,
}

impl LinkNotice {
    fn destination(&self) -> Option<String> {
        let text = editor_raw_utf16(self.header.window);
        let raw = text.get(self.range.start as usize..self.range.end as usize)?;
        let raw = String::from_utf16(raw).ok()?;
        let encoded = raw.trim_matches('"').strip_prefix(LINK_PREFIX)?;
        String::from_utf8(URL_SAFE_NO_PAD.decode(encoded).ok()?).ok()
    }
}

impl App {
    pub(in crate::app) fn markdown_link(&mut self, link: &LinkNotice) -> bool {
        let source = link.header.window;
        let message = link.message;
        if !matches!(message, WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_SETCURSOR) {
            return false;
        }
        let Some(index) = self.documents.iter().position(|doc| {
            doc.codex
                .as_ref()
                .is_some_and(|tab| tab.transcript_window() == source)
                || doc.data_mode() == ViewMode::Markdown
                    && !doc.response
                    && doc.data_view.as_ref().and_then(View::pretty_editor) == Some(source)
        }) else {
            return false;
        };
        if message == WM_SETCURSOR {
            cursor(32649); // IDC_HAND
            return true;
        }
        let Some(destination) = link.destination() else {
            return false;
        };
        if browser::is_url(&destination) && !destination.chars().any(char::is_control) {
            if message == WM_LBUTTONUP
                && let Err(error) = shell_open(self.window, OsStr::new(&destination))
            {
                self.show_error(error);
            }
            return true;
        }
        let Some((path, position)) = local_target(&destination) else {
            return false;
        };
        let doc = &self.documents[index];
        let in_chat = doc.codex.is_some();
        let path = if path.is_absolute() {
            path
        } else {
            let base = doc
                .codex
                .as_ref()
                .map(codex::Tab::root)
                .or_else(|| doc.path.as_deref().and_then(Path::parent))
                .or(self.root.as_deref());
            let Some(base) = base else {
                return true;
            };
            base.join(path)
        };
        let executable = file_actions::executable(&path);
        if executable != (message == WM_LBUTTONDBLCLK) {
            return true;
        }
        let result = if in_chat && !executable && position.is_none() && path.is_file() {
            self.open_codex_file(index, &path)
        } else {
            if in_chat {
                self.focus_editor_beside_codex(index);
            } else if self.active != Some(index) {
                self.activate(index, false);
            }
            if executable {
                self.run_executable(&path)
            } else {
                self.open_linked_file(&path, position)
            }
        };
        if let Err(error) = result {
            self.show_error(error);
        }
        true
    }
}

pub(in crate::app) fn enable_links(window: Handle) {
    const EM_SETEDITSTYLE: u32 = 0x0400 + 204;
    const SES_NOFOCUSLINKNOTIFY: usize = 32;
    send(
        window,
        EM_SETEDITSTYLE,
        SES_NOFOCUSLINKNOTIFY,
        SES_NOFOCUSLINKNOTIFY as isize,
    );
}

pub(in crate::app) fn local_target(url: &str) -> Option<(PathBuf, Option<(usize, usize)>)> {
    let (url, fragment) = url.split_once('#').unwrap_or((url, ""));
    let line = fragment
        .strip_prefix('L')
        .and_then(|value| value.split('-').next()?.parse::<usize>().ok())
        .filter(|&line| line > 0)
        .map(|line| (line, 1));
    if let Some(path) = terminal::file_url(url) {
        return Some((path, line));
    }
    let path = terminal::decode_url_path(url)?;
    let (path, position) = terminal::source_position(&path);
    let path = path
        .strip_prefix('/')
        .filter(|path| Path::new(path).is_absolute())
        .unwrap_or(path);
    let absolute = Path::new(path).is_absolute();
    let without_drive = path.strip_prefix(r"\\?\").unwrap_or(path);
    let tail = if absolute && without_drive.as_bytes().get(1) == Some(&b':') {
        &without_drive[2..]
    } else {
        without_drive
    };
    let local = Path::new(path);
    if path.is_empty()
        || tail.contains([':', '*', '?', '<', '>', '|', '"'])
        || !absolute
            && (local.has_root()
                || matches!(
                    local.components().next(),
                    Some(std::path::Component::Prefix(_))
                ))
    {
        return None;
    }
    Some((local.to_path_buf(), line.or(position)))
}

#[derive(Default)]
pub(in crate::app) struct Preview {
    body: String,
    inserts: Vec<(usize, Insert)>,
    table_bytes: usize,
    pub(super) pictures: HashMap<String, Picture>,
    width: Cell<i32>,
}

enum Insert {
    Row { columns: usize, header: bool },
    Image(Image),
}

impl Preview {
    pub fn parse(source: &str) -> io::Result<Self> {
        if source.len() > model::MAX_INPUT {
            return Err(io::Error::other(i18n::text("markdown.too_large")));
        }
        let mut renderer = Renderer::default();
        for event in Parser::new_ext(source, text::MARKDOWN_OPTIONS) {
            renderer.event(event);
            if renderer.body.len() + renderer.table_bytes > model::MAX_OUTPUT
                || renderer.inserts.len() > 32768
            {
                return Err(io::Error::other(i18n::text("markdown.too_large")));
            }
        }
        Ok(Self {
            body: renderer.body,
            inserts: renderer.inserts,
            table_bytes: renderer.table_bytes,
            ..Self::default()
        })
    }

    pub(super) fn sources(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        self.inserts
            .iter()
            .filter_map(|(_, insert)| {
                if let Insert::Image(image) = insert
                    && seen.insert(&image.src)
                {
                    Some(image.src.clone())
                } else {
                    None
                }
            })
            .take(48)
            .collect()
    }

    pub(in crate::app) fn write_body(&self, out: &mut String, width: i32) {
        let mut offset = 0;
        let mut cell_width = width;
        let mut budget = model::MAX_OUTPUT.saturating_sub(self.body.len() + self.table_bytes);
        for (at, insert) in &self.inserts {
            out.push_str(&self.body[offset..*at]);
            offset = *at;
            match insert {
                Insert::Row { columns, header } => {
                    // Give the row labels more room in multi-column comparison tables.
                    let extra = i32::from(*columns >= 4);
                    let unit = width / (*columns as i32 * 2 + extra);
                    cell_width = (2 * unit - 180).max(90);
                    out.push_str(r"{\trowd\trleft0\trgaph80");
                    for column in 1..=*columns {
                        out.push_str(r"\clvertalc\clbrdrt\brdrs\brdrw10\brdrcf5\clbrdrl\brdrs\brdrw10\brdrcf5\clbrdrb\brdrs\brdrw10\brdrcf5\clbrdrr\brdrs\brdrw10\brdrcf5");
                        if *header {
                            out.push_str(r"\clcbpat4");
                        }
                        let _ = write!(out, r"\cellx{}", (2 * column as i32 + extra) * unit);
                    }
                }
                Insert::Image(image) => {
                    let available = if image.in_table { cell_width } else { width };
                    let picture = self.pictures.get(&image.src);
                    image.write(out, picture, available, &mut budget);
                }
            }
        }
        out.push_str(&self.body[offset..]);
    }

    pub fn show(&self, editor: Handle, palette: Paint) -> io::Result<()> {
        let width = self.width.get();
        let mut rtf = document(palette);
        rtf.reserve(self.body.len() + 1);
        self.write_body(&mut rtf, if width == 0 { 9600 } else { width });
        rtf.push('}');
        let range = selection(editor);
        let mut scroll = Point::default();
        send(editor, EM_GETSCROLLPOS, 0, &mut scroll as *mut _ as isize);
        send(editor, EM_SETTARGETDEVICE, 0, 0);
        // Rich Edit drops embedded pictures when streaming into a read-only control.
        send(editor, EM_SETREADONLY, 0, 0);
        let result = set_editor_rtf(editor, &rtf);
        send(editor, EM_SETREADONLY, 1, 0);
        select(editor, range.start, range.end);
        send(editor, EM_SETSCROLLPOS, 0, &scroll as *const _ as isize);
        result
    }

    pub(super) fn fit(&self, editor: Handle, pixels: i32, palette: Paint) {
        let width = ((pixels * 1440 / palette.dpi) - 360).clamp(720, 30000);
        if !self.inserts.is_empty() && self.width.replace(width) != width {
            let _ = self.show(editor, palette);
        }
    }
}

pub(in crate::app) fn document(palette: Paint) -> String {
    let mut rtf =
        String::from(r"{\rtf1\ansi\uc1\deff0{\fonttbl{\f0 Segoe UI;}{\f1 Consolas;}}{\colortbl ;");
    for color in [
        palette.foreground,
        palette.accent,
        palette.highlight(Color::String),
        palette.control_rgb,
        palette.muted,
    ]
    .into_iter()
    .chain(palette.syntax_colors)
    {
        let _ = write!(
            rtf,
            r"\red{}\green{}\blue{};",
            color & 255,
            (color >> 8) & 255,
            (color >> 16) & 255
        );
    }
    rtf.push_str(r"}\f0\fs22\cf1 ");
    rtf
}

#[derive(Default)]
struct Renderer {
    body: String,
    inserts: Vec<(usize, Insert)>,
    table_bytes: usize,
    alignments: Vec<Alignment>,
    column: usize,
    header: bool,
    image: Option<Image>,
    html_block: Option<String>,
    lists: Vec<Option<u64>>,
    quotes: usize,
    paragraph: bool,
    code_language: Option<Language>,
    file_link: bool,
}

impl Renderer {
    fn begin_paragraph(&mut self, hanging: bool) {
        if self.paragraph {
            return;
        }
        self.paragraph = true;
        let indent = 280 * self.quotes + 360 * self.lists.len();
        let _ = write!(self.body, r"\pard\sa120\li{indent}");
        if hanging {
            self.body.push_str(r"\fi-260");
        }
        if self.quotes > 0 {
            self.body.push_str(r"\brdrl\brdrs\brdrw15\brsp100\brdrcf2");
        }
        self.body.push(' ');
    }

    fn end_paragraph(&mut self) {
        if std::mem::take(&mut self.paragraph) {
            self.body.push_str(r"\par ");
        }
    }

    fn event(&mut self, event: Event<'_>) {
        if let Some(image) = &mut self.image {
            match event {
                Event::Text(text) | Event::Code(text) => image.alt.push_str(&text),
                Event::End(TagEnd::Image) => {
                    let image = self.image.take().unwrap();
                    self.inserts.push((self.body.len(), Insert::Image(image)));
                }
                _ => {}
            }
            return;
        }
        match event {
            Event::Start(tag) => match tag {
                Tag::Table(alignments) => {
                    self.end_paragraph();
                    self.alignments = alignments;
                }
                Tag::TableHead | Tag::TableRow => {
                    // Account for the RTF cell borders and widths emitted during layout.
                    self.table_bytes += 32 + 180 * self.alignments.len();
                    self.header = matches!(tag, Tag::TableHead);
                    self.column = 0;
                    self.inserts.push((
                        self.body.len(),
                        Insert::Row {
                            columns: self.alignments.len(),
                            header: self.header,
                        },
                    ));
                }
                Tag::TableCell => {
                    self.body.push_str(r"{\pard\intbl\sb65\sa65\fs20");
                    self.body.push_str(match self.alignments.get(self.column) {
                        Some(Alignment::Center) => r"\qc",
                        Some(Alignment::Right) => r"\qr",
                        _ => r"\ql",
                    });
                    if self.header {
                        self.body.push_str(r"\b");
                    }
                    self.body.push(' ');
                    self.column += 1;
                }
                Tag::Paragraph => self.begin_paragraph(false),
                Tag::Heading { level, .. } => {
                    self.begin_paragraph(false);
                    let size = [48, 38, 32, 28, 25, 23][level as usize - 1];
                    let _ = write!(self.body, r"{{\sb140\b\fs{size}\cf2 ");
                }
                Tag::BlockQuote(_) => {
                    self.end_paragraph();
                    self.quotes += 1;
                }
                Tag::CodeBlock(kind) => {
                    self.begin_paragraph(false);
                    if let CodeBlockKind::Fenced(info) = kind {
                        self.code_language = Some(fenced_language(&info));
                    }
                    self.body.push_str(r"{\f1\cf3\highlight4 ");
                }
                Tag::HtmlBlock => {
                    self.html_block = Some(String::new());
                }
                Tag::List(start) => {
                    self.end_paragraph();
                    self.lists.push(start);
                }
                Tag::Item => {
                    self.begin_paragraph(true);
                    if let Some(Some(number)) = self.lists.last_mut() {
                        let _ = write!(self.body, r"{number}.\~");
                        *number = number.saturating_add(1);
                    } else {
                        self.body.push_str(r"\bullet\~");
                    }
                }
                Tag::Emphasis => self.body.push_str(r"{\i "),
                Tag::Strong => self.body.push_str(r"{\b "),
                Tag::Strikethrough => self.body.push_str(r"{\strike "),
                Tag::Link { dest_url, .. } => {
                    self.file_link =
                        browser::is_url(&dest_url) || local_target(&dest_url).is_some();
                    if self.file_link {
                        let encoded = URL_SAFE_NO_PAD.encode(dest_url.as_bytes());
                        let _ = write!(
                            self.body,
                            r#"{{\field{{\*\fldinst HYPERLINK "{LINK_PREFIX}{encoded}"}}{{\fldrslt "#
                        );
                    }
                    self.body.push_str(r"{\ul\cf2 ");
                }
                Tag::Image { dest_url, .. } => {
                    self.image = Some(Image::new(&dest_url, !self.alignments.is_empty()));
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph | TagEnd::Item => self.end_paragraph(),
                TagEnd::TableCell => self.body.push_str(r"\cell}"),
                TagEnd::TableHead | TagEnd::TableRow => self.body.push_str(r"\row}"),
                TagEnd::Table => {
                    self.alignments.clear();
                    self.body.push_str(r"{\pard\fs4\sa80\par}");
                }
                TagEnd::HtmlBlock => {
                    if let Some(html) = self.html_block.take() {
                        self.begin_paragraph(false);
                        self.html(&html);
                        self.end_paragraph();
                    }
                }
                TagEnd::Heading(_) | TagEnd::CodeBlock => {
                    self.code_language = None;
                    self.end_paragraph();
                    self.body.push('}');
                }
                TagEnd::BlockQuote(_) => {
                    self.end_paragraph();
                    self.quotes -= 1;
                }
                TagEnd::List(_) => {
                    self.lists.pop();
                }
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                    self.body.push('}');
                }
                TagEnd::Link => {
                    self.body.push('}');
                    if std::mem::take(&mut self.file_link) {
                        self.body.push_str("}}");
                    }
                }
                _ => {}
            },
            Event::Html(html) | Event::InlineHtml(html) => {
                if let Some(block) = &mut self.html_block {
                    block.push_str(&html);
                } else {
                    self.html(&html);
                }
            }
            Event::Text(text) => {
                if let Some(language) = self.code_language {
                    highlight_code(&mut self.body, &text, language);
                } else {
                    escape(&mut self.body, &text);
                }
            }
            Event::Code(code) => {
                self.body.push_str(r"{\f1\cf3\highlight4 ");
                escape(&mut self.body, &code);
                self.body.push('}');
            }
            Event::SoftBreak => self.body.push(' '),
            Event::HardBreak => self.body.push_str(r"\line "),
            Event::Rule => {
                self.end_paragraph();
                self.body
                    .push_str(r"\pard\sa120\brdrb\brdrs\brdrw15\brdrcf5\par ");
            }
            Event::TaskListMarker(checked) => {
                self.body
                    .push_str(if checked { r"\u9745?\~" } else { r"\u9744?\~" });
            }
            _ => {}
        }
    }

    fn html(&mut self, html: &str) {
        let fragment = scraper::Html::parse_fragment(html);
        for node in fragment.tree.nodes() {
            match node.value() {
                scraper::Node::Element(element) if element.name() == "img" => {
                    let mut image = Image::new(
                        element.attr("src").unwrap_or_default(),
                        !self.alignments.is_empty(),
                    );
                    image.alt = element.attr("alt").unwrap_or_default().to_owned();
                    image.width = element.attr("width").and_then(pictures::dimension);
                    image.height = element.attr("height").and_then(pictures::dimension);
                    self.inserts.push((self.body.len(), Insert::Image(image)));
                }
                scraper::Node::Element(element) if element.name() == "br" => {
                    self.body.push_str(r"\line ");
                }
                scraper::Node::Text(text) => escape(&mut self.body, text.trim_matches('\n')),
                _ => {}
            }
        }
    }
}

fn fenced_language(label: &str) -> Language {
    let name = label.split_whitespace().next().unwrap_or_default();
    let extension = match name {
        "rust" => "rs",
        "python" => "py",
        "javascript" => "js",
        "typescript" => "ts",
        "csharp" | "c#" => "cs",
        "c++" => "cpp",
        "shell" | "powershell" | "pwsh" | "console" => "sh",
        "ruby" => "rb",
        "diff" => return Language::Diff,
        other => other,
    };
    Language::from_path(Path::new(&format!("code.{extension}")))
}

pub(in crate::app) fn highlight_code(out: &mut String, source: &str, language: Language) {
    let mut offset = 0;
    for token in text::highlighting(source, language) {
        escape(out, &source[offset..token.start]);
        let color = 6 + crate::theme::syntax_index(token.color);
        let _ = write!(out, r"{{\cf{color} ");
        escape(out, &source[token.start..token.end]);
        out.push('}');
        offset = token.end;
    }
    escape(out, &source[offset..]);
}

pub(in crate::app) fn escape(output: &mut String, text: &str) {
    for unit in text.encode_utf16() {
        match unit {
            9 => output.push_str(r"\tab "),
            10 => output.push_str(r"\line "),
            32..=126 => {
                let ch = char::from(unit as u8);
                if matches!(ch, '{' | '}' | '\\') {
                    output.push('\\');
                }
                output.push(ch);
            }
            160..=65535 => {
                let _ = write!(output, r"\u{}?", unit as i16);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
#[test]
fn github_readme_renders_images_links_and_aligned_table_cells() -> io::Result<()> {
    let _ole = Ole::init()?;
    let class = "MakerMarkdownReadmeTest";
    setup(class, window_proc)?;
    chrome::register()?;
    let window = main_window(class)?;
    let mut app = App::new(window)?;
    let dir = std::env::temp_dir().join(format!("maker-readme-{}", std::process::id()));
    fs::create_dir_all(&dir)?;
    let icon = dir.join("icon 1.png");
    image::RgbImage::from_pixel(40, 25, image::Rgb([245, 5, 15]))
        .save(&icon)
        .map_err(io::Error::other)?;
    let source = r#"<img width="1200" height="750" src="icon%201.png" alt="screenshot" />

## Official Docs

1. [Official Docs](https://example.com/)
2. More

## Comparison Chart

Application Name | <img width="48" alt="" src="icon%201.png"> Quantum | Beta
--- | :---: | ---:
Linux | ☑ | ✕ |
Memory | **512 MB** | 31 MB |
Text | left\|right | ![missing](missing.png)

![icon](icon%201.png)

After table
"#;
    let tokens = text::highlighting(source, Language::Markdown);
    for (part, color) in [
        ("img", Color::Markup),
        ("width", Color::Property),
        ("[Official Docs](https://example.com/)", Color::Function),
        ("--- | :---: | ---:", Color::Markup),
        ("|", Color::Markup),
    ] {
        assert!(
            tokens
                .iter()
                .any(|token| token.color == color && &source[token.start..token.end] == part),
            "missing highlight for {part}"
        );
    }
    app.add_document(
        Some(dir.join("README.md")),
        "README.md".into(),
        source,
        Encoding::default(),
    )?;
    let index = app.active.unwrap();
    let editor = app.documents[index].editor;
    app.change_document_data_mode(index, ViewMode::Markdown)?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
    loop {
        app.complete_data_view(editor);
        if app.documents[index]
            .data_view
            .as_ref()
            .unwrap()
            .pending
            .is_none()
        {
            break;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let view = app.documents[index].data_view.as_ref().unwrap();
    let preview = view.markdown.as_ref().unwrap();
    let mut rtf = String::new();
    preview.write_body(&mut rtf, 13500);
    assert_eq!(rtf.matches(r"\pngblip").count(), 3);
    assert!(rtf.contains(r"\picwgoal720\pichgoal450"));
    assert!(rtf.contains(r"\picwgoal13500\pichgoal8438"));
    assert!(rtf.contains(r"\qc\b ") && rtf.contains(r"\qr\b "));
    assert!(rtf.contains(&URL_SAFE_NO_PAD.encode("https://example.com/")));
    assert_eq!(rtf.matches(r"\trowd").count(), 4);
    let edit = view.pretty;
    let text = editor_visible_text(edit);
    for expected in [
        "Quantum",
        "Linux",
        "☑",
        "✕",
        "512 MB",
        "left|right",
        "[missing]",
        "After table",
    ] {
        assert!(text.contains(expected), "{text:?}");
    }
    assert!(!text.contains("<img") && !text.contains("---") && !text.contains("screenshot"));
    let raw = editor_raw_utf16(edit);
    let at = |s: &str| {
        let word: Vec<_> = s.encode_utf16().collect();
        let offset = raw
            .windows(word.len())
            .position(|window| window == word)
            .unwrap();
        let mut p = Point::default();
        send(
            edit,
            EM_POSFROMCHAR,
            &mut p as *mut _ as usize,
            offset as isize,
        );
        (p.x, p.y)
    };
    let linux = at("Linux");
    let check = at("☑");
    let cross = at("✕");
    // Fallback symbol fonts can have different ascenders on the same baseline.
    let tolerance = app.px(5);
    assert!((linux.1 - check.1).abs() <= tolerance);
    assert!((check.1 - cross.1).abs() <= tolerance);
    assert!(
        linux.0 < check.0 && check.0 < cross.0,
        "{linux:?} {check:?} {cross:?}"
    );
    assert!(at("Memory").1 > linux.1);
    let pixel = rendered_pixel(Point { x: 30, y: 30 }, |dc| {
        send(edit, WM_PRINTCLIENT, dc as usize, 4);
    })?;
    assert_eq!(raw.iter().filter(|&&unit| unit == 0xfffc).count(), 3);
    assert!(editor_read_only(edit));
    assert_eq!(pixel, 0x0f05f5);
    preview.fit(edit, app.px(450), PAINT.get().unwrap());
    assert!(at("Linux").1 < linux.1);
    assert!(at("✕").0 < cross.0);
    assert_eq!(editor_text(editor), source);
    drop(app);
    unsafe { DestroyWindow(window) };
    fs::remove_file(icon)?;
    fs::remove_dir(dir)
}
