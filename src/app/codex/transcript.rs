use super::*;
use crate::app::data_view::markdown;
use std::{cell::OnceCell, collections::VecDeque, fmt::Write, rc::Rc};

#[derive(Clone, Copy)]
pub(super) enum Speaker {
    User,
    Assistant,
    Activity(&'static str),
    File(Language),
    Command,
    Change {
        language: Language,
        kind: EditKind,
        added: usize,
        removed: usize,
    },
}

#[derive(Clone, Copy)]
pub(super) enum EditKind {
    Added,
    Edited,
    Removed,
}

impl EditKind {
    fn label(self) -> &'static str {
        i18n::text(match self {
            Self::Added => "codex.file_added",
            Self::Edited => "codex.file_edited",
            Self::Removed => "codex.file_removed",
        })
    }
}

impl Speaker {
    fn is_work(self) -> bool {
        matches!(self, Self::Command | Self::Change { .. })
    }
}

enum Formatted {
    Rtf(String),
    Markdown(markdown::Preview),
}

struct Entry {
    speaker: Speaker,
    text: String,
    name: String,
    exit: Option<i64>,
    formatted: OnceCell<Formatted>,
    path: Option<PathBuf>,
    thumbnail: Option<Rc<attachment::Thumbnail>>,
    sent: bool,
}

#[derive(Default)]
pub(super) struct Transcript {
    entries: VecDeque<Entry>,
    bytes: usize,
    first: u64,
}

impl Transcript {
    pub fn entry(&mut self, speaker: Speaker, text: &str) -> u64 {
        let id = self.first + self.entries.len() as u64;
        self.entries.push_back(Entry {
            speaker,
            text: String::new(),
            name: String::new(),
            exit: None,
            formatted: OnceCell::new(),
            path: None,
            thumbnail: None,
            sent: false,
        });
        self.append(id, text);
        id
    }

    pub fn command(&mut self, command: &str) -> u64 {
        let id = self.entry(Speaker::Command, "");
        if let Some(entry) = self.by_id(id) {
            entry.name = command.chars().take(385).collect();
        }
        id
    }

    pub fn finish_command(&mut self, id: u64, command: &str, exit: Option<i64>, output: &str) {
        if self.by_id(id).is_some_and(|entry| entry.text.is_empty()) {
            self.append(id, output);
        }
        if let Some(entry) = self.by_id(id) {
            if !command.is_empty() {
                entry.name = command.chars().take(385).collect();
            }
            entry.exit = exit;
            entry.formatted.take();
        }
    }

    pub fn changed_file(&mut self, name: &str, patch: &str, language: Language, kind: EditKind) {
        let mut added = 0;
        let mut removed = 0;
        let mut preview = Vec::new();
        let has_hunks = patch.lines().any(|line| line.starts_with("@@"));
        let mut in_hunk = false;
        for line in patch.lines() {
            if line.starts_with("@@") {
                in_hunk = true;
            }
            let changed = if in_hunk && line.starts_with('+') {
                added += 1;
                true
            } else if in_hunk && line.starts_with('-') {
                removed += 1;
                true
            } else {
                false
            };
            if changed && preview.len() < 6 {
                preview.push(line);
            }
        }
        if !has_hunks {
            match kind {
                EditKind::Added => added = patch.lines().count(),
                EditKind::Removed => removed = patch.lines().count(),
                EditKind::Edited => {}
            }
        }
        let body = if preview.is_empty() {
            excerpt(patch)
        } else {
            excerpt(&preview.join("\n"))
        };
        let id = self.entry(
            Speaker::Change {
                language,
                kind,
                added,
                removed,
            },
            &body,
        );
        if let Some(entry) = self.by_id(id) {
            entry.name = name.chars().take(150).collect();
        }
    }

    pub fn has_work(&self) -> bool {
        self.entries.iter().any(|entry| entry.speaker.is_work())
    }

    fn by_id(&mut self, id: u64) -> Option<&mut Entry> {
        let offset = id.checked_sub(self.first)?;
        self.entries.get_mut(offset as usize)
    }

    pub fn has_paths(&self) -> bool {
        self.paths().next().is_some()
    }

    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.entries
            .iter()
            .rev()
            .filter_map(|entry| entry.path.as_deref())
    }

    pub fn local_file(&mut self, path: &Path, body: &str, sent: bool) {
        self.file_with_thumbnail(path, body, attachment::Thumbnail::read(path), sent);
    }

    pub fn file_with_thumbnail(
        &mut self,
        path: &Path,
        body: &str,
        thumbnail: Option<Rc<attachment::Thumbnail>>,
        sent: bool,
    ) {
        let id = self.file(&file_name(path), body, Language::from_path(path));
        if path.is_absolute()
            && let Some(entry) = self.by_id(id)
        {
            entry.path = Some(path.to_path_buf());
            entry.thumbnail = thumbnail;
            entry.sent = sent;
        }
    }

    pub fn file(&mut self, name: &str, body: &str, language: Language) -> u64 {
        let body = excerpt(body);
        let id = self.entry(Speaker::File(language), &body);
        if let Some(entry) = id
            .checked_sub(self.first)
            .and_then(|offset| self.entries.get_mut(offset as usize))
        {
            entry.name = name.chars().take(150).collect();
        }
        id
    }

    pub fn append(&mut self, id: u64, text: &str) -> bool {
        let Some(entry) = id
            .checked_sub(self.first)
            .and_then(|offset| self.entries.get_mut(offset as usize))
        else {
            return false;
        };
        let text = if matches!(entry.speaker, Speaker::Command) {
            let budget = 1536usize.saturating_sub(entry.text.len());
            &text[..text.floor_char_boundary(budget.min(text.len()))]
        } else {
            let excess = text.len().saturating_sub(LOG_LIMIT);
            &text[text.ceil_char_boundary(excess)..]
        };
        if text.is_empty() {
            return false;
        }
        entry.text.push_str(text);
        entry.formatted.take();
        self.bytes += text.len();
        while self.bytes > LOG_LIMIT || self.entries.len() > 768 {
            if self.entries.len() == 1 {
                let only = self.entries.front_mut().unwrap();
                let cut = only.text.ceil_char_boundary(self.bytes - LOG_LIMIT);
                only.text.drain(..cut);
                self.bytes -= cut;
                break;
            }
            self.bytes -= self.entries.pop_front().unwrap().text.len();
            self.first += 1;
        }
        true
    }

    pub fn clear(&mut self) {
        self.first += self.entries.len() as u64;
        self.entries.clear();
        self.bytes = 0;
    }

    pub fn relabel(&mut self) {
        for entry in &mut self.entries {
            entry.formatted.take();
        }
    }

    pub fn rtf(
        &self,
        palette: Paint,
        width: i32,
        work_details: bool,
    ) -> (String, Vec<preview::Picture>) {
        let mut document = markdown::document(palette);
        let mut pictures = Vec::new();
        let bubble_limit = (width * 1440 / palette.dpi * 86 / 100).max(440);
        let mut in_work = false;
        let columns =
            ((width - 22 * palette.dpi / 96) / (7 * palette.dpi / 96).max(1)).max(14) as usize;
        for entry in &self.entries {
            let work = entry.speaker.is_work();
            if work && !in_work {
                document.push_str(r"{\pard\li110\sb145\sa45\cf5\b\fs18 ");
                markdown::escape(&mut document, i18n::text("codex.work_log"));
                document.push_str(r"\par}");
            }
            in_work = work;
            if work && !work_details {
                format_work_row(&mut document, entry, columns);
                continue;
            }
            if let (Some(path), Some(thumbnail)) = (&entry.path, &entry.thumbnail) {
                let picture =
                    preview::Picture::new(path, thumbnail.clone(), width, palette.dpi, entry.sent);
                let height = (picture.height() * 1440 + palette.dpi - 1) / palette.dpi;
                let _ = write!(
                    document,
                    r"{{\pard\sb75\sa75\sl-{height}\slmult0\fs2 \u8291?\u8292?\par}}"
                );
                pictures.push(picture);
                continue;
            }
            let body = match entry.formatted.get_or_init(|| format_entry(entry)) {
                Formatted::Rtf(rtf) => rtf,
                Formatted::Markdown(preview) => {
                    document.push_str(r"{\pard\sb100\sa60\b\fs19\cf2 Codex\par}{\f0\fs22\cf1 ");
                    preview.write_body(
                        &mut document,
                        (width * 1440 / palette.dpi - 360).clamp(720, 30000),
                    );
                    document.push('}');
                    continue;
                }
            };
            if matches!(entry.speaker, Speaker::User) {
                let natural_width = entry
                    .text
                    .lines()
                    .map(|line| {
                        line.chars()
                            .map(|ch| if ch.is_ascii() { 105 } else { 195 })
                            .sum::<i32>()
                    })
                    .max()
                    .unwrap_or(0);
                let bubble_width = (natural_width + 350).clamp(440, bubble_limit);
                let _ = write!(
                    document,
                    r"{{\pard\sa45\fs2\par}}{{\trowd\trqr\trgaph155\clbrdrt\brdrs\brdrw10\brdrcf4\clbrdrl\brdrs\brdrw10\brdrcf4\clbrdrb\brdrs\brdrw10\brdrcf4\clbrdrr\brdrs\brdrw10\brdrcf4\clcbpat4\cellx{bubble_width}\pard\intbl\f0\fs20\cf1\sb45\sa45 "
                );
                document.push_str(body);
                document.push_str(r"\cell\row}{\pard\fs2\sa60\par}");
            } else {
                document.push_str(body);
            }
        }
        document.push('}');
        (document, pictures)
    }
}

fn compact(text: &str, columns: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut result = String::new();
    let mut used = 0;
    for ch in line.chars() {
        used += if ch.is_ascii() { 1 } else { 2 };
        if used >= columns {
            result.push('…');
            break;
        }
        result.push(ch);
    }
    result
}

fn shell_payload(command: &str) -> &str {
    let trimmed = command.trim_start();
    let (program, args) = if let Some(quoted) = trimmed.strip_prefix('"') {
        let Some(pair) = quoted.split_once('"') else {
            return command;
        };
        pair
    } else {
        let Some(pair) = trimmed.split_once(char::is_whitespace) else {
            return command;
        };
        pair
    };
    let name = file_name(Path::new(program)).to_ascii_lowercase();
    let flags: &[&str] = match name.as_str() {
        "pwsh" | "pwsh.exe" | "powershell" | "powershell.exe" => &["-command ", "-c "],
        "cmd" | "cmd.exe" => &["/c "],
        "bash" | "bash.exe" | "sh" | "sh.exe" => &["-lc ", "-c "],
        _ => return command,
    };
    let args = args.trim();
    let lower = args.to_ascii_lowercase();
    for flag in flags {
        if let Some(at) = lower
            .find(flag)
            .filter(|&at| at == 0 || lower.as_bytes()[at - 1].is_ascii_whitespace())
        {
            let payload = args[at + flag.len()..].trim();
            return payload
                .strip_prefix('"')
                .and_then(|quoted| quoted.strip_suffix('"'))
                .unwrap_or(payload);
        }
    }
    command
}

fn format_work_row(out: &mut String, entry: &Entry, columns: usize) {
    out.push_str(r"{\pard\li185\sa35\cf5\fs18 ");
    match entry.speaker {
        Speaker::Command => {
            let failed = entry.exit.is_some_and(|exit| exit != 0);
            out.push_str(r"\u8250?\~ ");
            markdown::escape(
                out,
                &compact(
                    shell_payload(&entry.name),
                    columns.saturating_sub(if failed { 13 } else { 3 }).max(6),
                ),
            );
            if failed {
                out.push_str(r"\~ ");
                markdown::escape(
                    out,
                    &format!("{} {}", i18n::text("codex.exit_code"), entry.exit.unwrap()),
                );
            }
        }
        Speaker::Change {
            kind,
            added,
            removed,
            ..
        } => {
            markdown::escape(out, kind.label());
            out.push_str(r"\~{\cf1 ");
            let counts = format!("+{added} -{removed}");
            let name_columns = columns
                .saturating_sub(kind.label().chars().count() * 2 + counts.len() + 3)
                .max(6);
            let name = file_name(Path::new(&entry.name));
            markdown::escape(out, &compact(&name, name_columns));
            out.push_str(r"}\~ ");
            let _ = write!(
                out,
                r"{{\cf{} +{added}}}\~{{\cf{} -{removed}}}",
                6 + crate::theme::syntax_index(Color::DiffAdded),
                6 + crate::theme::syntax_index(Color::DiffRemoved)
            );
        }
        _ => {}
    }
    out.push_str(r"\par}");
}

fn format_entry(entry: &Entry) -> Formatted {
    let mut out = String::new();
    match entry.speaker {
        Speaker::User => {
            markdown::escape(&mut out, &entry.text);
        }
        Speaker::Assistant => {
            if let Ok(preview) = markdown::Preview::parse(&entry.text) {
                return Formatted::Markdown(preview);
            }
            out.push_str(r"{\pard\sb100\sa60\b\fs19\cf2 Codex\par}{\pard\f0\fs22\cf1\sa120 ");
            markdown::escape(&mut out, &entry.text);
            out.push_str(r"\par}");
        }
        Speaker::Activity(label) => {
            out.push_str(r"{\pard\li105\sb55\sa70\cf5\fs18\brdrl\brdrs\brdrw15\brdrcf4\brsp75 ");
            if !label.is_empty() {
                out.push_str(r"{\b ");
                markdown::escape(&mut out, i18n::text(label));
                out.push_str(r"}\~\~");
            }
            markdown::escape(&mut out, &entry.text);
            out.push_str(r"\par}");
        }
        Speaker::Command => {
            format_work_row(&mut out, entry, 128);
            if !entry.text.is_empty() {
                out.push_str(r"{\pard\li310\sa70\cf5\f1\fs18 ");
                markdown::escape(&mut out, &excerpt(&entry.text));
                out.push_str(r"\par}");
            }
        }
        Speaker::File(language) | Speaker::Change { language, .. } => {
            if entry.speaker.is_work() {
                format_work_row(&mut out, entry, 128);
            }
            out.push_str(r"{\pard\li130\ri40\sb85\sa80\fs19\cf1 {\b\cf2 ");
            if !entry.speaker.is_work() {
                markdown::escape(&mut out, &entry.name);
            }
            out.push('}');
            if !entry.text.is_empty() {
                out.push_str(r"\line {\f1\highlight4 ");
                for (index, line) in entry.text.lines().enumerate() {
                    if index > 0 {
                        out.push_str(r"\line ");
                    }
                    if let Some(code) = line.strip_prefix('+').or_else(|| line.strip_prefix('-')) {
                        markdown::highlight_code(&mut out, &line[..1], Language::Diff);
                        markdown::highlight_code(&mut out, code, language);
                    } else {
                        markdown::highlight_code(&mut out, line, language);
                    }
                }
                out.push('}');
            }
            out.push_str(r"\par}");
        }
    }
    Formatted::Rtf(out)
}

pub(super) fn excerpt(text: &str) -> String {
    let mut lines = text.trim_end().lines();
    let mut result = String::new();
    for (i, line) in lines.by_ref().take(5).enumerate() {
        if i > 0 {
            result.push('\n');
        }
        let mut chars = line.chars();
        result.extend(chars.by_ref().take(116));
        if chars.next().is_some() {
            result.push('…');
        }
    }
    if lines.next().is_some() {
        result.push_str("\n…");
    }
    result
}
