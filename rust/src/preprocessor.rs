use std::borrow::Cow;
use std::collections::BTreeSet;

use super::{newline_len, unity::Defines};

#[derive(Clone, Copy)]
pub(super) enum Token {
    Code {
        close: usize,
        braces: usize,
        parens: usize,
    },
    Comment,
    String {
        start: usize,
        quotes: usize,
        dollars: usize,
        verbatim: bool,
        multiline: bool,
    },
}

struct ConditionalBranch {
    parent_active: bool,
    matched: bool,
    active: bool,
}

// Only active text changes lexer state. Disabled text is directive trivia.
pub(super) fn preprocess<'a>(src: &'a [u8], defines: Option<&Defines>) -> Cow<'a, [u8]> {
    if !src.contains(&b'#') {
        return Cow::Borrowed(src);
    }
    let mut result = src.to_vec();
    let mut symbols = defines.map_or_else(
        || Cow::Owned(BTreeSet::new()),
        |set| Cow::Borrowed(&set.names),
    );
    let mut branches: Vec<ConditionalBranch> = Vec::new();
    let mut tokens = vec![Token::Code {
        close: 0,
        braces: 0,
        parens: 0,
    }];
    let mut start = 0;
    while start < src.len() {
        let mut end = start;
        while end < src.len() && newline_len(src, end) == 0 {
            end += 1;
        }
        let next = if end < src.len() {
            end + newline_len(src, end)
        } else {
            end
        };
        let text = String::from_utf8_lossy(&src[start..end]);
        let text = text.trim_start_matches(char::is_whitespace);
        let active = branches.last().is_none_or(|branch| branch.active);
        let directive = (!active || matches!(tokens.as_slice(), [Token::Code { close: 0, .. }]))
            && text.starts_with('#');
        if directive {
            let text = text[1..].trim_start();
            let split = text
                .find(|c: char| !c.is_alphanumeric() && c != '_')
                .unwrap_or(text.len());
            let (name, rest) = text.split_at(split);
            let rest = rest.split("//").next().unwrap_or("").trim();
            match name {
                "define" if active => {
                    symbols.to_mut().insert(rest.to_owned());
                }
                "undef" if active => {
                    symbols.to_mut().remove(rest);
                }
                "if" => {
                    let enabled = expression(rest, &symbols);
                    branches.push(ConditionalBranch {
                        parent_active: active,
                        matched: enabled,
                        active: active && enabled,
                    });
                }
                "elif" => {
                    if let Some(branch) = branches.last_mut() {
                        let enabled = expression(rest, &symbols);
                        branch.active = branch.parent_active && !branch.matched && enabled;
                        branch.matched |= enabled;
                    }
                }
                "else" => {
                    if let Some(branch) = branches.last_mut() {
                        branch.active = branch.parent_active && !branch.matched;
                        branch.matched = true;
                    }
                }
                "endif" => {
                    branches.pop();
                }
                _ => {}
            }
        } else if active {
            lex(&src[start..next], start, &mut tokens);
        }
        if directive || !active {
            result[start..end].fill(b' ');
        }
        start = next;
    }
    Cow::Owned(result)
}

pub(super) fn lex(src: &[u8], offset: usize, tokens: &mut Vec<Token>) {
    let mut i = 0;
    while i < src.len() {
        match *tokens.last().unwrap() {
            Token::Comment => {
                if src[i..].starts_with(b"*/") {
                    tokens.pop();
                    i += 2;
                } else {
                    i += 1;
                }
            }
            Token::String {
                start,
                quotes,
                dollars,
                verbatim,
                multiline,
            } => {
                if quotes == 1 && !verbatim && src[i] == b'\\' {
                    i = (i + 2).min(src.len());
                } else if src[i] == b'"' {
                    let n = src[i..].iter().take_while(|&&c| c == b'"').count();
                    if quotes == 1 && verbatim && n >= 2 {
                        i += 2;
                    } else if n >= quotes {
                        tokens.pop();
                        i += quotes;
                    } else {
                        i += n;
                    }
                } else if dollars > 0 && src[i] == b'{' {
                    let n = src[i..].iter().take_while(|&&c| c == b'{').count();
                    if quotes == 1 && n >= 2 {
                        i += 2;
                    } else if n >= dollars {
                        i += n;
                        tokens.push(Token::Code {
                            close: dollars,
                            braces: 0,
                            parens: 0,
                        });
                    } else {
                        i += n;
                    }
                } else if quotes == 1 && !verbatim && newline_len(src, i) > 0 {
                    tokens.pop();
                } else if quotes > 1 && !multiline && newline_len(src, i) > 0 {
                    *tokens.last_mut().unwrap() = Token::String {
                        start,
                        quotes,
                        dollars,
                        verbatim,
                        multiline: true,
                    };
                    i += 1;
                } else {
                    i += 1;
                }
            }
            Token::Code {
                close,
                braces,
                parens,
            } => {
                if src[i..].starts_with(b"//") {
                    return;
                }
                if src[i..].starts_with(b"/*") {
                    tokens.push(Token::Comment);
                    i += 2;
                    continue;
                }
                if src[i] == b'\'' {
                    i += 1;
                    while i < src.len() && newline_len(src, i) == 0 {
                        if src[i] == b'\\' {
                            i = (i + 2).min(src.len());
                        } else if src[i] == b'\'' {
                            i += 1;
                            break;
                        } else {
                            i += 1;
                        }
                    }
                    continue;
                }
                if close > 0 && src[i] == b'}' {
                    if braces == 0 && src[i..].iter().take_while(|&&c| c == b'}').count() >= close {
                        tokens.pop();
                        i += close;
                        continue;
                    }
                    *tokens.last_mut().unwrap() = Token::Code {
                        close,
                        braces: braces.saturating_sub(1),
                        parens,
                    };
                } else if close > 0 && src[i] == b'{' {
                    *tokens.last_mut().unwrap() = Token::Code {
                        close,
                        braces: braces + 1,
                        parens,
                    };
                } else if close > 0 && matches!(src[i], b'(' | b')') {
                    let parens = if src[i] == b'(' {
                        parens + 1
                    } else {
                        parens.saturating_sub(1)
                    };
                    *tokens.last_mut().unwrap() = Token::Code {
                        close,
                        braces,
                        parens,
                    };
                }
                let mut j = i;
                let mut dollars = 0;
                let mut verbatim = false;
                if src[j] == b'@' {
                    verbatim = true;
                    j += 1;
                }
                while src.get(j) == Some(&b'$') {
                    dollars += 1;
                    j += 1;
                }
                if !verbatim && src.get(j) == Some(&b'@') {
                    verbatim = true;
                    j += 1;
                }
                if src.get(j) == Some(&b'"') {
                    let n = src[j..].iter().take_while(|&&c| c == b'"').count();
                    let quotes = if !verbatim && n >= 3 { n } else { 1 };
                    tokens.push(Token::String {
                        start: offset + i,
                        quotes,
                        dollars,
                        verbatim,
                        multiline: false,
                    });
                    i = j + quotes;
                } else {
                    i += 1;
                }
            }
        }
    }
}

fn expression(text: &str, symbols: &BTreeSet<String>) -> bool {
    struct Expr<'a> {
        text: &'a str,
        symbols: &'a BTreeSet<String>,
    }
    impl Expr<'_> {
        fn eat(&mut self, token: &str) -> bool {
            self.text = self.text.trim_start();
            if let Some(rest) = self.text.strip_prefix(token) {
                self.text = rest;
                true
            } else {
                false
            }
        }
        fn atom(&mut self) -> Option<bool> {
            if self.eat("!") {
                return Some(!self.atom()?);
            }
            if self.eat("(") {
                let value = self.or()?;
                return (self.eat(")") || self.text.is_empty()).then_some(value);
            }
            self.text = self.text.trim_start();
            let end = self
                .text
                .find(|c: char| !c.is_alphanumeric() && c != '_')
                .unwrap_or(self.text.len());
            if end == 0 {
                return None;
            }
            let name = &self.text[..end];
            self.text = &self.text[end..];
            Some(match name {
                "true" => true,
                "false" => false,
                _ => self.symbols.contains(name),
            })
        }
        fn equal(&mut self) -> Option<bool> {
            let mut value = self.atom()?;
            loop {
                if self.eat("==") {
                    value = value == self.atom()?;
                } else if self.eat("!=") {
                    value = value != self.atom()?;
                } else {
                    return Some(value);
                }
            }
        }
        fn and(&mut self) -> Option<bool> {
            let mut value = self.equal()?;
            while self.eat("&&") {
                value &= self.equal()?;
            }
            Some(value)
        }
        fn or(&mut self) -> Option<bool> {
            let mut value = self.and()?;
            while self.eat("||") {
                value |= self.and()?;
            }
            Some(value)
        }
    }
    let mut expr = Expr { text, symbols };
    let value = expr.or();
    value.unwrap_or(false) && expr.text.trim().is_empty()
}
