use super::{Color, Token, identifier};

#[derive(Default)]
pub(super) struct Lexer {
    stack: Vec<Mode>,
}

#[derive(Clone, Copy)]
enum Mode {
    Text,
    Tag { closing: bool },
    Expression { braces: usize },
}

fn token(tokens: &mut Vec<Token>, start: usize, len: usize, color: Color) {
    tokens.push(Token {
        start,
        end: start + len,
        color,
    });
}

fn name_len(text: &str) -> usize {
    text.find(|c| !identifier(c) && !matches!(c, '-' | ':' | '.'))
        .unwrap_or(text.len())
}

impl Lexer {
    pub fn step(
        &mut self,
        tail: &str,
        start: usize,
        previous: &str,
        tokens: &mut Vec<Token>,
    ) -> Option<usize> {
        let mode = self.stack.last().copied();
        let in_markup = matches!(mode, Some(Mode::Text | Mode::Tag { .. }));
        if in_markup && tail.starts_with('{') {
            self.stack.push(Mode::Expression { braces: 1 });
            return Some(1);
        }
        if let Some(Mode::Expression { braces }) = self.stack.last_mut() {
            if tail.starts_with('{') {
                *braces += 1;
            } else if tail.starts_with('}') {
                *braces -= 1;
                if *braces == 0 {
                    self.stack.pop();
                }
            }
        }
        match mode {
            Some(Mode::Tag { closing }) => {
                let delimiter = if tail.starts_with("/>") {
                    2
                } else if tail.starts_with('>') {
                    1
                } else {
                    0
                };
                if delimiter != 0 {
                    token(tokens, start, delimiter, Color::Bracket(0));
                    self.stack.pop();
                    if closing && matches!(self.stack.last(), Some(Mode::Text)) {
                        self.stack.pop();
                    } else if !closing && delimiter == 1 {
                        self.stack.push(Mode::Text);
                    }
                    return Some(delimiter);
                }
                let ch = tail.chars().next()?;
                let name = name_len(tail);
                if matches!(ch, '"' | '\'') {
                    let len = tail[1..].find(ch).map_or(tail.len(), |end| end + 2);
                    token(tokens, start, len, Color::String);
                    Some(len)
                } else if name != 0 {
                    token(tokens, start, name, Color::Property);
                    Some(name)
                } else {
                    Some(ch.len_utf8())
                }
            }
            Some(Mode::Text) => {
                if tail.starts_with('<')
                    && let Some(len) = self.head(tail, start, tokens)
                {
                    return Some(len);
                }
                let first = tail.chars().next()?.len_utf8();
                let len = tail[first..]
                    .find(['<', '{'])
                    .map_or(tail.len(), |end| first + end);
                token(tokens, start, len, Color::Literal);
                Some(len)
            }
            _ if tail.starts_with("</")
                || tail.starts_with('<')
                    && matches!(
                        previous,
                        "" | "="
                            | "("
                            | "["
                            | "{"
                            | ","
                            | ":"
                            | "?"
                            | "&"
                            | "|"
                            | ">"
                            | "return"
                            | "yield"
                    ) =>
            {
                self.head(tail, start, tokens)
            }
            _ => None,
        }
    }

    fn head(&mut self, tail: &str, start: usize, tokens: &mut Vec<Token>) -> Option<usize> {
        let closing = tail.starts_with("</");
        let prefix = if closing { 2 } else { 1 };
        let rest = &tail[prefix..];
        let name = if rest.starts_with('>') {
            0
        } else {
            if !rest.starts_with(|ch: char| ch.is_alphabetic() || matches!(ch, '_' | '$')) {
                return None;
            }
            name_len(rest)
        };
        let after = &rest[name..];
        if !after.is_empty()
            && !after.starts_with(|ch: char| ch.is_whitespace() || matches!(ch, '>' | '/'))
        {
            return None;
        }
        if after
            .trim_start()
            .strip_prefix("extends")
            .is_some_and(|rest| rest.starts_with(char::is_whitespace))
        {
            return None;
        }
        token(tokens, start, prefix, Color::Bracket(0));
        if name != 0 {
            let label = &rest[..name];
            let color = if label.starts_with(char::is_uppercase) || label.contains('.') {
                Color::Type
            } else {
                Color::Markup
            };
            token(tokens, start + prefix, name, color);
        }
        self.stack.push(Mode::Tag { closing });
        Some(prefix + name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{Language, highlighting_with_jsx};

    #[test]
    fn jsx_colors_component_tags_and_keeps_embedded_javascript() {
        let source = "const id = <T,>(x: T) => x; const view = <><UI.Card title=\"Hi\">{x < 3 ? <p>it's ok</p> : null}</UI.Card><App /></>;";
        let tokens = highlighting_with_jsx(source, Language::TypeScript, true);
        let count = |spelling, color| {
            tokens
                .iter()
                .filter(|t| &source[t.start..t.end] == spelling && t.color == color)
                .count()
        };
        assert_eq!(count("UI.Card", Color::Type), 2);
        assert_eq!(count("App", Color::Type), 1);
        assert_eq!(count("p", Color::Markup), 2);
        assert_eq!(count("title", Color::Property), 1);
        assert_eq!(count("3", Color::Number), 1);
        assert_eq!(count("it's ok", Color::Literal), 1);
        assert_eq!(count("T", Color::Markup), 0);
    }
}
