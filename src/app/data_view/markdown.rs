use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::fmt::Write;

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
        let Some((path, position)) = link.destination().as_deref().and_then(local_target) else {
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

pub(in crate::app) struct Preview(String);

impl Preview {
    pub fn parse(source: &str) -> io::Result<Self> {
        Self::parse_with_colors(source, false)
    }

    pub fn parse_colored(source: &str) -> io::Result<Self> {
        Self::parse_with_colors(source, true)
    }

    fn parse_with_colors(source: &str, color_code: bool) -> io::Result<Self> {
        if source.len() > model::MAX_INPUT {
            return Err(io::Error::other(i18n::text("markdown.too_large")));
        }
        let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
        let mut renderer = Renderer {
            color_code,
            ..Renderer::default()
        };
        for event in Parser::new_ext(source, options) {
            renderer.event(event);
            if renderer.body.len() > model::MAX_OUTPUT {
                return Err(io::Error::other(i18n::text("markdown.too_large")));
            }
        }
        Ok(Self(renderer.body))
    }

    pub fn show(&self, editor: Handle, palette: Paint) -> io::Result<()> {
        let mut rtf = document(palette);
        rtf.reserve(self.0.len() + 1);
        rtf.push_str(&self.0);
        rtf.push('}');
        let range = selection(editor);
        let mut scroll = Point::default();
        send(editor, EM_GETSCROLLPOS, 0, &mut scroll as *mut _ as isize);
        send(editor, EM_SETTARGETDEVICE, 0, 0);
        let result = set_editor_rtf(editor, &rtf);
        select(editor, range.start, range.end);
        send(editor, EM_SETSCROLLPOS, 0, &scroll as *const _ as isize);
        result
    }

    pub fn body(&self) -> &str {
        &self.0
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
    lists: Vec<Option<u64>>,
    quotes: usize,
    paragraph: bool,
    color_code: bool,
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
        match event {
            Event::Start(tag) => match tag {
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
                    if self.color_code
                        && let CodeBlockKind::Fenced(info) = kind
                    {
                        self.code_language = Some(fenced_language(&info));
                    }
                    self.body.push_str(r"{\f1\cf3\highlight4 ");
                }
                Tag::HtmlBlock => {
                    self.begin_paragraph(false);
                    self.body.push_str(r"{\f1\cf3\highlight4 ");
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
                    self.file_link = local_target(&dest_url).is_some();
                    if self.file_link {
                        let encoded = URL_SAFE_NO_PAD.encode(dest_url.as_bytes());
                        let _ = write!(
                            self.body,
                            r#"{{\field{{\*\fldinst HYPERLINK "{LINK_PREFIX}{encoded}"}}{{\fldrslt "#
                        );
                    }
                    self.body.push_str(r"{\ul\cf2 ");
                }
                Tag::Image { .. } => self.body.push_str(r"{\i\cf5 ["),
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph | TagEnd::Item => self.end_paragraph(),
                TagEnd::Heading(_) | TagEnd::CodeBlock | TagEnd::HtmlBlock => {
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
                TagEnd::Image => self.body.push_str("]}"),
                _ => {}
            },
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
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
