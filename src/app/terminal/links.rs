use super::{CellPos, Screen};
use crate::app::browser;
use std::{
    collections::{HashMap, HashSet},
    fs,
    ops::Range,
    path::{Component, Path, PathBuf, Prefix},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Web(String),
    File {
        path: PathBuf,
        position: Option<(usize, usize)>,
    },
}

pub(super) struct Link {
    pub target: Target,
    pub spans: Vec<(usize, Range<usize>)>,
}

impl Link {
    pub fn has(&self, (row, column): CellPos) -> bool {
        self.columns(row)
            .is_some_and(|columns| columns.contains(&column))
    }

    pub fn columns(&self, row: usize) -> Option<&Range<usize>> {
        self.spans
            .iter()
            .find_map(|(line, columns)| (*line == row).then_some(columns))
    }
}

struct Names {
    checked: Instant,
    names: HashSet<String>,
    spaces: bool,
}

impl Names {
    fn read(directory: &Path) -> Self {
        // Bare names use a shared directory listing. Explicit paths are resolved when opened.
        let local = matches!(directory.components().next(),
            Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)));
        let names: HashSet<_> = local
            .then(|| fs::read_dir(directory).ok())
            .flatten()
            .into_iter()
            .flatten()
            .take(8192)
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .map(|name| name.to_lowercase())
            .collect();
        let spaces = names
            .iter()
            .any(|name| name.chars().any(char::is_whitespace));
        Self {
            checked: Instant::now(),
            names,
            spaces,
        }
    }

    fn has(&self, name: &str) -> bool {
        self.names.contains(&name.to_lowercase())
    }
}

#[derive(Default)]
pub(super) struct Cache {
    key: Option<(u64, usize, usize)>,
    checked: Option<Instant>,
    names: HashMap<PathBuf, Names>,
    links: Vec<Link>,
}

impl Cache {
    pub fn visible(
        &mut self,
        screen: &Screen,
        revision: u64,
        first: usize,
        rows: usize,
        directory: &Path,
    ) -> &mut [Link] {
        let key = (revision, first, rows);
        if self.key != Some(key)
            || self
                .checked
                .is_some_and(|checked| checked.elapsed() >= Duration::from_secs(2))
        {
            // Keep listings shared across paints and short output bursts.
            self.names
                .retain(|_, names| names.checked.elapsed() < Duration::from_secs(1));
            self.key = Some(key);
            self.checked = Some(Instant::now());
            self.rebuild(screen, first, rows, directory);
        }
        &mut self.links
    }

    fn rebuild(&mut self, screen: &Screen, first: usize, rows: usize, directory: &Path) {
        self.links.clear();
        let mut row = first;
        while row > 0 && first - row < 32 && screen.wrap_end(row - 1).is_some() {
            row -= 1;
        }
        let last = first + rows;
        let mut text = String::new();
        let mut cells = Vec::new();
        while row < last {
            let start = row;
            text.clear();
            cells.clear();
            while let Some(line) = screen.line(row) {
                let wrap = screen.wrap_end(row);
                let length = wrap.unwrap_or(line.len()).min(line.len());
                for (column, cell) in line[..length]
                    .iter()
                    .enumerate()
                    .filter(|(_, cell)| cell.width > 0)
                {
                    let byte = text.len();
                    text.push(cell.ch);
                    text.push_str(&cell.marks);
                    cells.push((byte, row, column, cell.width as usize));
                }
                row += 1;
                if wrap.is_none() || text.len() >= 8192 {
                    break;
                }
            }
            if row == start {
                break;
            }
            let text = text.trim_end();
            if text.is_empty() {
                continue;
            }
            let base = screen.directory_at(start).unwrap_or(directory);
            if self.names.len() >= 16 && !self.names.contains_key(base) {
                // Only the small number of working directories visible in this view are cached.
                self.names.clear();
            }
            let names = self
                .names
                .entry(base.to_owned())
                .or_insert_with(|| Names::read(base));
            for (bytes, target) in scan(text, base, names) {
                let start = cells.partition_point(|(byte, _, _, _)| *byte < bytes.start);
                let mut spans: Vec<(usize, Range<usize>)> = Vec::new();
                for &(_, row, column, width) in cells[start..]
                    .iter()
                    .take_while(|(byte, _, _, _)| *byte < bytes.end)
                {
                    if let Some((line, columns)) = spans.last_mut()
                        && *line == row
                    {
                        columns.end = column + width;
                    } else {
                        spans.push((row, column..column + width));
                    }
                }
                if spans.iter().any(|(row, _)| (first..last).contains(row)) {
                    self.links.push(Link { target, spans });
                }
            }
        }
    }
}

fn trim_token(value: &str) -> &str {
    let mut value = value.trim_matches(|ch: char| ch.is_whitespace() || matches!(ch, '<' | '>'));
    value = value.trim_start_matches(['(', '[', '{']);
    loop {
        let Some(last) = value.chars().last() else {
            return value;
        };
        let matching = match last {
            ')' => Some('('),
            ']' => Some('['),
            '}' => Some('{'),
            _ => None,
        };
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '"' | '\'')
            || matching
                .is_some_and(|open| value.matches(last).count() > value.matches(open).count())
        {
            value = &value[..value.len() - last.len_utf8()];
        } else {
            return value;
        }
    }
}

fn web(value: &str) -> Option<String> {
    if value
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control() || ch == '\\')
    {
        return None;
    }
    if browser::is_url(value) {
        let (_, body) = value.split_once("://")?;
        let authority = body.split(['/', '?', '#']).next()?;
        let first = authority.chars().next()?;
        (first.is_alphanumeric() || first == '[').then(|| value.to_owned())
    } else if value
        .get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("www."))
    {
        browser::inferred_https_url(value)
    } else {
        None
    }
}

pub(in crate::app) fn file_url(value: &str) -> Option<PathBuf> {
    if !value.get(..7)?.eq_ignore_ascii_case("file://") {
        return None;
    }
    let (host, path) = value[7..].split_once('/')?;
    let path = path.split(['?', '#']).next()?;
    let path = decode_url_path(path)?.replace('/', "\\");
    let path = if host.is_empty() || host.eq_ignore_ascii_case("localhost") {
        PathBuf::from(path)
    } else {
        PathBuf::from(format!(r"\\{host}\{path}"))
    };
    (path.is_absolute() && explicit(&path, path.to_str()?)).then_some(path)
}

pub(in crate::app) fn decode_url_path(path: &str) -> Option<String> {
    let mut decoded = Vec::new();
    let mut bytes = path.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let hex = |byte| char::from(byte).to_digit(16).map(|digit| digit as u8);
            decoded.push((hex(bytes.next()?)? << 4) | hex(bytes.next()?)?);
        } else {
            decoded.push(byte);
        }
    }
    let decoded = String::from_utf8(decoded).ok()?;
    (!decoded.chars().any(char::is_control)).then_some(decoded)
}

pub(in crate::app) fn source_position(value: &str) -> (&str, Option<(usize, usize)>) {
    if let Some((start, numbers)) = value
        .strip_suffix(')')
        .and_then(|value| value.rsplit_once('('))
        && let (row, column) = numbers.split_once(',').unwrap_or((numbers, "1"))
        && let (Ok(row), Ok(column)) = (row.trim().parse::<usize>(), column.trim().parse::<usize>())
        && row > 0
        && column > 0
    {
        return (start, Some((row, column)));
    }
    let split = |value: &str| {
        let (path, number) = value.rsplit_once(':')?;
        let number = number.parse::<usize>().ok()?;
        (number > 0 && !path.is_empty()).then_some(number)
    };
    if let Some(last) = split(value) {
        let prefix = value.rsplit_once(':').unwrap().0;
        if let Some(row) = split(prefix) {
            return (prefix.rsplit_once(':').unwrap().0, Some((row, last)));
        }
        return (prefix, Some((last, 1)));
    }
    (value, None)
}

fn explicit(path: &Path, text: &str) -> bool {
    matches!(path.components().next(), Some(Component::Prefix(prefix))
        if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_) | Prefix::UNC(_, _) | Prefix::VerbatimUNC(_, _)))
        && path.is_absolute()
        || !path.has_root()
            && !matches!(path.components().next(), Some(Component::Prefix(_)))
            && text.contains(['/', '\\'])
            && text
                .chars()
                .any(|ch| ch.is_alphabetic() || matches!(ch, '.' | '_'))
}

fn file(value: &str, base: &Path, names: &Names) -> Option<Target> {
    if let Some(path) = file_url(value) {
        return Some(Target::File {
            path,
            position: None,
        });
    }
    let (value, position) = if names.has(value) {
        (value, None)
    } else {
        source_position(value)
    };
    let path = Path::new(value);
    let tail = value.strip_prefix(r"\\?\").unwrap_or(value);
    let tail = if path.is_absolute() && tail.as_bytes().get(1) == Some(&b':') {
        &tail[2..]
    } else {
        tail
    };
    if tail
        .chars()
        .any(|ch| ch.is_control() || matches!(ch, ':' | '*' | '?' | '<' | '>' | '|' | '"'))
        || !(explicit(path, value) || names.has(value))
    {
        return None;
    }
    Some(Target::File {
        path: if path.is_absolute() {
            path.to_owned()
        } else {
            base.join(path)
        },
        position,
    })
}

fn scan(text: &str, base: &Path, names: &Names) -> Vec<(Range<usize>, Target)> {
    let mut links = Vec::new();
    let mut cursor = 0;
    while cursor < text.len() {
        let rest = &text[cursor..];
        let remaining = rest.trim_start_matches(|ch: char| ch.is_whitespace() || ch == '>');
        cursor += rest.len() - remaining.len();
        let Some(first) = remaining.chars().next() else {
            break;
        };
        if matches!(first, '"' | '\'' | '<') {
            let close = if first == '<' { '>' } else { first };
            let inner = &remaining[1..];
            let mut end = inner.find(close);
            if first == '\'' {
                while let Some(at) = end.filter(|&at| inner[at + 1..].starts_with('\'')) {
                    end = inner[at + 2..].find(close).map(|next| at + 2 + next);
                }
            }
            if let Some(end) = end {
                let raw = &inner[..end];
                let value = if first == '\'' {
                    raw.replace("''", "'")
                } else {
                    raw.to_owned()
                };
                if let Some(target) = web(&value)
                    .map(Target::Web)
                    .or_else(|| file(&value, base, names))
                {
                    links.push((cursor + 1..cursor + 1 + end, target));
                    cursor += end + 2;
                    continue;
                }
            }
            cursor += 1;
            continue;
        }
        let first_end = remaining
            .find(|ch: char| ch.is_whitespace() || matches!(ch, '"' | '<' | '>'))
            .unwrap_or(remaining.len());
        let raw = &remaining[..first_end];
        let word = if names.has(raw) { raw } else { trim_token(raw) };
        let mut matched = word;
        let mut target = file(word, base, names).or_else(|| web(word).map(Target::Web));
        let (path, _) = source_position(word);
        let path = Path::new(path);
        let extend_path = explicit(path, word)
            && path.extension().is_none()
            && !word.ends_with(['/', '\\'])
            && !matches!(target, Some(Target::Web(_)));
        if names.spaces || extend_path {
            let mut end = first_end;
            for _ in 0..8 {
                let next = &remaining[end..];
                let rest = next.trim_start();
                if rest.is_empty()
                    || rest.len() == next.len()
                    || rest.starts_with(['"', '\'', '<', '>'])
                {
                    break;
                }
                let length = rest
                    .find(|ch: char| ch.is_whitespace() || matches!(ch, '"' | '<' | '>'))
                    .unwrap_or(rest.len());
                let next_word = &rest[..length];
                if Path::new(next_word).is_absolute() || web(next_word).is_some() {
                    break;
                }
                end += next.len() - rest.len() + length;
                if end > 1024 {
                    break;
                }
                let candidate = trim_token(&remaining[..end]);
                let (name, position) = source_position(candidate);
                let path = Path::new(name);
                let complete = path.extension().is_some()
                    || position.is_some()
                    || name.ends_with(['/', '\\'])
                    || remaining[end..].starts_with('>');
                if (names.has(name) || extend_path && complete)
                    && let Some(found) = file(candidate, base, names)
                {
                    matched = candidate;
                    target = Some(found);
                    if extend_path {
                        break;
                    }
                }
            }
        }
        if let Some(target) = target {
            let start = matched.as_ptr() as usize - text.as_ptr() as usize;
            links.push((start..start + matched.len(), target));
            cursor = start + matched.len();
        } else {
            cursor += first_end;
        }
    }
    links
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_paths_with_spaces_and_source_positions_without_eating_punctuation() {
        let base = Path::new(r"C:\repo");
        let names = Names {
            checked: Instant::now(),
            names: HashSet::from([
                "maker.rs".into(),
                "my notes.txt".into(),
                "dockerfile".into(),
            ]),
            spaces: true,
        };
        let text = r#"at (https://example.com/(page)), maker.rs:8:3 C:\Program Files\tool.exe 'D:\it''s copy.txt' my notes.txt Dockerfile ./src/lib.rs(27,4)"#;
        let links = scan(text, base, &names);
        assert_eq!(
            links
                .iter()
                .map(|(range, _)| &text[range.clone()])
                .collect::<Vec<_>>(),
            [
                "https://example.com/(page)",
                "maker.rs:8:3",
                r"C:\Program Files\tool.exe",
                r"D:\it''s copy.txt",
                "my notes.txt",
                "Dockerfile",
                "./src/lib.rs(27,4)"
            ]
        );
        assert_eq!(
            links[1].1,
            Target::File {
                path: base.join("maker.rs"),
                position: Some((8, 3))
            }
        );
        assert_eq!(
            links[3].1,
            Target::File {
                path: PathBuf::from(r"D:\it's copy.txt"),
                position: None
            }
        );
        assert_eq!(
            links[6].1,
            Target::File {
                path: base.join("./src/lib.rs"),
                position: Some((27, 4))
            }
        );
        assert_eq!(source_position("main.cpp(27)"), ("main.cpp", Some((27, 1))));
        assert_eq!(
            source_position("Program.cs(27, 4)"),
            ("Program.cs", Some((27, 4)))
        );
        assert_eq!(
            file_url("file:///C:/my%20notes.txt"),
            Some(PathBuf::from(r"C:\my notes.txt"))
        );
        assert!(
            scan(
                "Finished in 1/20 Optional Notes. javascript:open",
                base,
                &names
            )
            .is_empty()
        );
    }

    #[test]
    fn wrapped_unicode_links_span_rows_and_remember_the_directory_of_the_output() {
        let base = Path::new(r"C:\old");
        let mut screen = Screen::new(16, 8);
        screen.set_directory(base.to_owned());
        screen.feed("./한글-경로/프로젝트.rs:3:2\r\n".as_bytes());
        screen.feed(b"\x1b]9;9;D:\\new");
        screen.feed(b" directory\x1b\\./src/main.rs\r\nhttps://example.com/long");
        let mut cache = Cache::default();
        let links = cache.visible(&screen, 0, 0, 8, base);
        assert_eq!(links.len(), 3);
        assert_eq!(
            links[0].target,
            Target::File {
                path: base.join("./한글-경로/프로젝트.rs"),
                position: Some((3, 2)),
            }
        );
        assert!(links[0].has((0, 3)));
        assert!(links[0].has((1, 0)));
        assert_eq!(
            links[1].target,
            Target::File {
                path: Path::new(r"D:\new directory").join("./src/main.rs"),
                position: None,
            }
        );
        assert_eq!(
            links[2].target,
            Target::Web("https://example.com/long".into())
        );
        assert!(links[2].spans.len() > 1);
        let continued = cache.visible(&screen, 0, 1, 1, base);
        assert_eq!(continued.len(), 1);
        assert!(continued[0].has((1, 0)));
    }
}
