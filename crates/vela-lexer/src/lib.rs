//! Vela lexer — source text into tokens with byte-accurate spans.
//!
//! v0.1 scope (ADR 0004): keywords for the frozen language plus the reserved
//! `async`/`await`/`trait` (lexed so the parser can reject them with a clear
//! message). String interpolation (`${…}`) is deferred — string literals are
//! lexed raw for now.

use vela_ast::Span;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    // literals
    Int(i64),
    Float(f64),
    Str(String),
    Char(char),
    Ident(String),
    // keywords (frozen v0.1)
    Let,
    Mut,
    Fn,
    Struct,
    Enum,
    Impl,
    Match,
    If,
    Else,
    While,
    For,
    In,
    Return,
    Use,
    Pub,
    True,
    False,
    // reserved — not in v0.1; the parser rejects these
    Async,
    Await,
    Trait,
    // operators / punctuation
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    EqEq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    AndAnd,
    OrOr,
    Bang,
    Eq,
    Question,
    QuestionQuestion,
    Dot,
    Comma,
    Colon,
    ColonColon,
    Semi,
    Arrow,    // ->
    FatArrow, // =>
    Pipe,     // |
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Eof,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub kind: Tok,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LexError {
    pub msg: String,
    pub span: Span,
}

/// Tokenize `src`. Always returns a token stream ending in `Eof`; lexing errors
/// are collected separately so several can be reported at once.
pub fn lex(src: &str) -> (Vec<Token>, Vec<LexError>) {
    Lexer::new(src).run()
}

struct Lexer<'a> {
    src: &'a str,
    chars: Vec<(usize, char)>,
    i: usize,
    tokens: Vec<Token>,
    errors: Vec<LexError>,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            chars: src.char_indices().collect(),
            i: 0,
            tokens: Vec::new(),
            errors: Vec::new(),
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.i).map(|&(_, c)| c)
    }
    fn peek2(&self) -> Option<char> {
        self.chars.get(self.i + 1).map(|&(_, c)| c)
    }
    /// Byte offset of char at index `k` (or end of source).
    fn byte_at(&self, k: usize) -> u32 {
        match self.chars.get(k) {
            Some(&(b, _)) => b as u32,
            None => self.src.len() as u32,
        }
    }
    fn bump(&mut self) -> Option<char> {
        let c = self.peek();
        if c.is_some() {
            self.i += 1;
        }
        c
    }

    fn push(&mut self, kind: Tok, start: usize) {
        let span = Span::new(self.byte_at(start), self.byte_at(self.i));
        self.tokens.push(Token { kind, span });
    }

    fn run(mut self) -> (Vec<Token>, Vec<LexError>) {
        while self.i < self.chars.len() {
            let start = self.i;
            let c = self.peek().unwrap();
            match c {
                c if c.is_whitespace() => {
                    self.bump();
                }
                '/' if self.peek2() == Some('/') => self.line_comment(),
                '/' if self.peek2() == Some('*') => self.block_comment(start),
                '"' => self.string(start),
                '\'' => self.char_lit(start),
                c if c.is_ascii_digit() => self.number(start),
                c if is_ident_start(c) => self.ident(start),
                _ => self.operator(start),
            }
        }
        let end = self.src.len() as u32;
        self.tokens.push(Token {
            kind: Tok::Eof,
            span: Span::new(end, end),
        });
        (self.tokens, self.errors)
    }

    fn line_comment(&mut self) {
        while let Some(c) = self.peek() {
            if c == '\n' {
                break;
            }
            self.bump();
        }
    }

    fn block_comment(&mut self, start: usize) {
        self.bump(); // '/'
        self.bump(); // '*'
        let mut depth = 1;
        while depth > 0 {
            match (self.peek(), self.peek2()) {
                (Some('/'), Some('*')) => {
                    self.bump();
                    self.bump();
                    depth += 1;
                }
                (Some('*'), Some('/')) => {
                    self.bump();
                    self.bump();
                    depth -= 1;
                }
                (Some(_), _) => {
                    self.bump();
                }
                (None, _) => {
                    self.errors.push(LexError {
                        msg: "unterminated block comment".into(),
                        span: Span::new(self.byte_at(start), self.src.len() as u32),
                    });
                    break;
                }
            }
        }
    }

    fn string(&mut self, start: usize) {
        self.bump(); // opening "
        let mut out = String::new();
        loop {
            match self.bump() {
                Some('"') => {
                    self.push(Tok::Str(out), start);
                    return;
                }
                Some('\\') => match self.bump() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => out.push('\r'),
                    Some('\\') => out.push('\\'),
                    Some('"') => out.push('"'),
                    Some('0') => out.push('\0'),
                    Some(other) => {
                        self.errors.push(LexError {
                            msg: format!("unknown escape `\\{other}`"),
                            span: Span::new(self.byte_at(start), self.byte_at(self.i)),
                        });
                        out.push(other);
                    }
                    None => break,
                },
                Some(c) => out.push(c),
                None => break,
            }
        }
        self.errors.push(LexError {
            msg: "unterminated string literal".into(),
            span: Span::new(self.byte_at(start), self.src.len() as u32),
        });
    }

    fn char_lit(&mut self, start: usize) {
        self.bump(); // opening '
        let ch = match self.bump() {
            Some('\\') => match self.bump() {
                Some('n') => Some('\n'),
                Some('t') => Some('\t'),
                Some('r') => Some('\r'),
                Some('\\') => Some('\\'),
                Some('\'') => Some('\''),
                Some('0') => Some('\0'),
                other => other,
            },
            other => other,
        };
        match (ch, self.peek()) {
            (Some(c), Some('\'')) => {
                self.bump();
                self.push(Tok::Char(c), start);
            }
            _ => self.errors.push(LexError {
                msg: "invalid or unterminated char literal".into(),
                span: Span::new(self.byte_at(start), self.byte_at(self.i)),
            }),
        }
    }

    fn number(&mut self, start: usize) {
        while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
            self.bump();
        }
        // float only if a digit follows the dot (so `1.foo` is Int then Dot)
        let is_float =
            self.peek() == Some('.') && matches!(self.peek2(), Some(c) if c.is_ascii_digit());
        if is_float {
            self.bump(); // '.'
            while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                self.bump();
            }
            let text = &self.src[self.byte_at(start) as usize..self.byte_at(self.i) as usize];
            self.push(Tok::Float(text.parse().unwrap()), start);
        } else {
            let text = &self.src[self.byte_at(start) as usize..self.byte_at(self.i) as usize];
            match text.parse::<i64>() {
                Ok(n) => self.push(Tok::Int(n), start),
                Err(_) => {
                    let span = Span::new(self.byte_at(start), self.byte_at(self.i));
                    self.errors.push(LexError {
                        msg: format!("integer literal out of range: {text}"),
                        span,
                    });
                    self.push(Tok::Int(0), start);
                }
            }
        }
    }

    fn ident(&mut self, start: usize) {
        while matches!(self.peek(), Some(c) if is_ident_continue(c)) {
            self.bump();
        }
        let text = &self.src[self.byte_at(start) as usize..self.byte_at(self.i) as usize];
        let kind = keyword(text).unwrap_or_else(|| Tok::Ident(text.to_string()));
        self.push(kind, start);
    }

    fn operator(&mut self, start: usize) {
        let c = self.bump().unwrap();
        let kind = match c {
            '+' => Tok::Plus,
            '-' => {
                if self.peek() == Some('>') {
                    self.bump();
                    Tok::Arrow
                } else {
                    Tok::Minus
                }
            }
            '*' => Tok::Star,
            '/' => Tok::Slash,
            '%' => Tok::Percent,
            '=' => match self.peek() {
                Some('=') => {
                    self.bump();
                    Tok::EqEq
                }
                Some('>') => {
                    self.bump();
                    Tok::FatArrow
                }
                _ => Tok::Eq,
            },
            '!' => {
                if self.peek() == Some('=') {
                    self.bump();
                    Tok::Ne
                } else {
                    Tok::Bang
                }
            }
            '<' => {
                if self.peek() == Some('=') {
                    self.bump();
                    Tok::Le
                } else {
                    Tok::Lt
                }
            }
            '>' => {
                if self.peek() == Some('=') {
                    self.bump();
                    Tok::Ge
                } else {
                    Tok::Gt
                }
            }
            '&' if self.peek() == Some('&') => {
                self.bump();
                Tok::AndAnd
            }
            '|' if self.peek() == Some('|') => {
                self.bump();
                Tok::OrOr
            }
            '|' => Tok::Pipe,
            '?' => {
                if self.peek() == Some('?') {
                    self.bump();
                    Tok::QuestionQuestion
                } else {
                    Tok::Question
                }
            }
            '.' => Tok::Dot,
            ',' => Tok::Comma,
            ':' => {
                if self.peek() == Some(':') {
                    self.bump();
                    Tok::ColonColon
                } else {
                    Tok::Colon
                }
            }
            ';' => Tok::Semi,
            '(' => Tok::LParen,
            ')' => Tok::RParen,
            '{' => Tok::LBrace,
            '}' => Tok::RBrace,
            '[' => Tok::LBracket,
            ']' => Tok::RBracket,
            other => {
                self.errors.push(LexError {
                    msg: format!("unexpected character `{other}`"),
                    span: Span::new(self.byte_at(start), self.byte_at(self.i)),
                });
                return;
            }
        };
        self.push(kind, start);
    }
}

fn is_ident_start(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}
fn is_ident_continue(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

fn keyword(s: &str) -> Option<Tok> {
    Some(match s {
        "let" => Tok::Let,
        "mut" => Tok::Mut,
        "fn" => Tok::Fn,
        "struct" => Tok::Struct,
        "enum" => Tok::Enum,
        "impl" => Tok::Impl,
        "match" => Tok::Match,
        "if" => Tok::If,
        "else" => Tok::Else,
        "while" => Tok::While,
        "for" => Tok::For,
        "in" => Tok::In,
        "return" => Tok::Return,
        "use" => Tok::Use,
        "pub" => Tok::Pub,
        "true" => Tok::True,
        "false" => Tok::False,
        "async" => Tok::Async,
        "await" => Tok::Await,
        "trait" => Tok::Trait,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<Tok> {
        let (toks, errs) = lex(src);
        assert!(errs.is_empty(), "unexpected lex errors: {errs:?}");
        toks.into_iter().map(|t| t.kind).collect()
    }

    #[test]
    fn let_binding() {
        assert_eq!(
            kinds("let x = 42"),
            vec![
                Tok::Let,
                Tok::Ident("x".into()),
                Tok::Eq,
                Tok::Int(42),
                Tok::Eof
            ]
        );
    }

    #[test]
    fn maximal_munch() {
        assert_eq!(
            kinds("== = -> => :: ?? && || <= >="),
            vec![
                Tok::EqEq,
                Tok::Eq,
                Tok::Arrow,
                Tok::FatArrow,
                Tok::ColonColon,
                Tok::QuestionQuestion,
                Tok::AndAnd,
                Tok::OrOr,
                Tok::Le,
                Tok::Ge,
                Tok::Eof
            ]
        );
    }

    #[test]
    fn float_vs_int_dot() {
        assert_eq!(kinds("3.25"), vec![Tok::Float(3.25), Tok::Eof]);
        assert_eq!(
            kinds("1.foo"),
            vec![Tok::Int(1), Tok::Dot, Tok::Ident("foo".into()), Tok::Eof]
        );
    }

    #[test]
    fn string_escapes() {
        assert_eq!(
            kinds(r#""hi\n\t\"end""#),
            vec![Tok::Str("hi\n\t\"end".into()), Tok::Eof]
        );
    }

    #[test]
    fn keywords_and_idents() {
        assert_eq!(
            kinds("fn foo struct enum match"),
            vec![
                Tok::Fn,
                Tok::Ident("foo".into()),
                Tok::Struct,
                Tok::Enum,
                Tok::Match,
                Tok::Eof
            ]
        );
    }

    #[test]
    fn comments_skipped() {
        assert_eq!(
            kinds("let // line\n x /* block /* nested */ */ = 1"),
            vec![
                Tok::Let,
                Tok::Ident("x".into()),
                Tok::Eq,
                Tok::Int(1),
                Tok::Eof
            ]
        );
    }

    #[test]
    fn spans_are_byte_accurate() {
        let (toks, _) = lex("ab cd");
        assert_eq!(toks[0].span, Span::new(0, 2)); // ab
        assert_eq!(toks[1].span, Span::new(3, 5)); // cd
    }

    #[test]
    fn unicode_ident_spans() {
        // 'λ' is 2 bytes; the following ident must start at byte 3, not char 2.
        let (toks, errs) = lex("λ x");
        assert!(errs.is_empty());
        assert_eq!(toks[0].kind, Tok::Ident("λ".into()));
        assert_eq!(toks[1].span, Span::new(3, 4));
    }

    #[test]
    fn unterminated_string_reports_error() {
        let (_, errs) = lex("\"oops");
        assert_eq!(errs.len(), 1);
        assert!(errs[0].msg.contains("unterminated string"));
    }

    #[test]
    fn lex_error_paths_report_spans_and_dont_panic() {
        // unterminated block comment → one error spanning from `/*` to EOF
        let src = "/* open";
        let (_, errs) = lex(src);
        assert_eq!(errs.len(), 1);
        assert!(errs[0].msg.contains("unterminated block comment"));
        assert_eq!(errs[0].span.start, 0);
        assert_eq!(errs[0].span.end, src.len() as u32);

        // invalid/unterminated char literal (`'ab` — second char isn't `'`)
        let (_, errs) = lex("'ab");
        assert_eq!(errs.len(), 1);
        assert!(errs[0].msg.contains("char literal"));

        // an unexpected character names itself and carries a non-empty span
        let (_, errs) = lex("@");
        assert_eq!(errs.len(), 1);
        assert!(errs[0].msg.contains("unexpected character"));
        assert!(errs[0].msg.contains('@'));
        assert!(errs[0].span.end > errs[0].span.start);
    }
}
