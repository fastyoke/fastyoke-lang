// SPDX-FileCopyrightText: 2026 FastYoke, Inc.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The lexer: the first stage of the pipeline, turning source text into a
//! lossless token stream for the parser.
//!
//! Every byte of the input ends up in exactly one place: a token's own text
//! or a piece of trivia (whitespace, comments) attached as *leading* trivia
//! to the token that follows it. Trivia at the end of the file attaches to
//! the `Eof` token. Concatenating leading trivia and token text over the
//! token stream reproduces the input byte for byte; that is the lossless
//! law the tree and the printer build on.
//!
//! The lexer never fails. Malformed input (an unterminated string, a byte
//! the grammar has no use for) becomes an [`TokenKind::Error`] token that
//! still carries its bytes, and [`crate::parse`] turns each into a
//! `syntax/*` diagnostic.
//!
//! Lexical conventions worth knowing:
//!
//! - Identifiers are `[A-Za-z_][A-Za-z0-9_]*` and may contain `-` between
//!   two alphanumerics (`lead-detail`, `order-tracker`), so `a-b` is one
//!   identifier and subtraction is written `a - b`. Dotted paths
//!   (`company_ref.name`, `acme.order-tracker`) are identifier, `.`,
//!   identifier: the parser joins them.
//! - A name that collides with a reserved word is written in backticks
//!   (`` `sort` ``); the backticks stay in the token text and
//!   [`Token::name`] strips them.
//! - `#` followed by six hex digits is a colour (`#4f46e5`); `#` followed by
//!   an identifier is an id pin (`#leads-main`). A pin that is exactly six
//!   hex characters lexes as a colour; pins are chosen accordingly.
//! - An integer immediately followed by `d`, `h`, `m` or `s` is a duration
//!   (`90d`).

use crate::keywords;
use crate::Span;

/// Kinds of trivia.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TriviaKind {
    /// Spaces, tabs and newlines (CR and LF are kept as written).
    Whitespace,
    /// `// …` to the end of the line, exclusive of the newline.
    LineComment,
    /// `/* … */`.
    BlockComment,
    /// `/// …` to the end of the line.
    DocComment,
}

/// A piece of trivia.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trivia {
    /// What kind of trivia.
    pub kind: TriviaKind,
    /// The exact bytes.
    pub text: String,
    /// Byte range in the source.
    pub span: Span,
}

/// Why a token is an [`TokenKind::Error`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// A `"` string that reached the end of the line or the file.
    UnterminatedString,
    /// A `"""` (or `#"""`) raw string that reached the end of the file.
    UnterminatedRawString,
    /// A `` ` `` quoted identifier that reached the end of the line or file.
    UnterminatedQuotedIdent,
    /// A `/*` comment that reached the end of the file.
    UnterminatedBlockComment,
    /// A `#` with nothing usable after it.
    LoneHash,
    /// A byte the grammar has no use for.
    UnexpectedChar,
}

impl ErrorKind {
    /// The catalog entry for this error.
    #[must_use]
    pub const fn meta(self) -> &'static crate::diagnostics::DiagMeta {
        use crate::diagnostics::DiagMeta;
        match self {
            Self::UnterminatedString => DiagMeta::SYNTAX_UNTERMINATED_STRING,
            Self::UnterminatedRawString => DiagMeta::SYNTAX_UNTERMINATED_RAW_STRING,
            Self::UnterminatedQuotedIdent => DiagMeta::SYNTAX_UNTERMINATED_QUOTED_IDENTIFIER,
            Self::UnterminatedBlockComment => DiagMeta::SYNTAX_UNTERMINATED_BLOCK_COMMENT,
            Self::LoneHash => DiagMeta::SYNTAX_LONE_HASH,
            Self::UnexpectedChar => DiagMeta::SYNTAX_UNEXPECTED_CHARACTER,
        }
    }

    /// The `syntax/*` diagnostic code for this error.
    #[must_use]
    pub const fn code(self) -> &'static str {
        self.meta().code
    }
}

/// Kinds of tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    /// A plain or backtick-quoted identifier (including contextual words).
    Ident,
    /// One of the reserved words.
    Keyword,
    /// A `"…"` string with escapes; the text keeps the quotes.
    Str,
    /// A `"""…"""` raw string, or a hashed one (`#"""…"""#`); the text keeps
    /// the delimiters.
    RawStr,
    /// A decimal integer.
    Int,
    /// A decimal number with a fractional part.
    Float,
    /// `#rrggbb`.
    Color,
    /// `#identifier`.
    IdPin,
    /// `<int><d|h|m|s>`.
    Duration,
    /// Punctuation: `{ } ( ) [ ] , : = == != < <= > >= + - * / . ! ->`.
    Punct,
    /// End of input; carries the trailing trivia.
    Eof,
    /// Malformed input, kept verbatim.
    Error(ErrorKind),
}

/// A token with its leading trivia.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    /// What kind of token.
    pub kind: TokenKind,
    /// The token's own text (empty for `Eof`).
    pub text: String,
    /// Byte range of `text` in the source.
    pub span: Span,
    /// Whitespace and comments that precede the token.
    pub leading: Vec<Trivia>,
    /// For a quoted identifier holding a doubled backtick, its name with the
    /// escapes read; [`Self::name`] returns it. `None` for every other token.
    pub(crate) unescaped: Option<Box<str>>,
}

impl Token {
    /// The identifier's name with its quoting backticks removed and each
    /// doubled backtick inside read as one (```` `a``b` ```` names `` a`b ``). For
    /// every other kind this is the token text.
    #[must_use]
    pub fn name(&self) -> &str {
        if let Some(unescaped) = &self.unescaped {
            return unescaped;
        }
        if self.kind == TokenKind::Ident {
            self.text
                .strip_prefix('`')
                .and_then(|t| t.strip_suffix('`'))
                .unwrap_or(&self.text)
        } else {
            &self.text
        }
    }

    /// Whether this token is the word `word` (reserved or contextual). A
    /// backtick-quoted identifier is never a word: quoting is how a name
    /// escapes keyword treatment.
    #[must_use]
    pub fn is_word(&self, word: &str) -> bool {
        matches!(self.kind, TokenKind::Ident | TokenKind::Keyword)
            && !self.text.starts_with('`')
            && self.text == word
    }

    /// Whether this token is an identifier or a reserved word: something
    /// that may follow a `.` in a path, where no ambiguity is possible.
    #[must_use]
    pub fn is_wordlike(&self) -> bool {
        matches!(self.kind, TokenKind::Ident | TokenKind::Keyword)
    }

    /// Whether this is a punctuation token with exactly this text.
    #[must_use]
    pub fn is_punct(&self, p: &str) -> bool {
        self.kind == TokenKind::Punct && self.text == p
    }

    /// Byte range covering the leading trivia and the token.
    #[must_use]
    pub fn full_span(&self) -> Span {
        let start = self
            .leading
            .first()
            .map_or(self.span.start, |t| t.span.start);
        Span::new(start, self.span.end)
    }

    /// The catalog entry when this is an error token.
    #[must_use]
    pub const fn error_meta(&self) -> Option<&'static crate::diagnostics::DiagMeta> {
        match self.kind {
            TokenKind::Error(kind) => Some(kind.meta()),
            _ => None,
        }
    }

    /// The `syntax/*` code when this is an error token.
    #[must_use]
    pub const fn error_code(&self) -> Option<&'static str> {
        match self.error_meta() {
            Some(meta) => Some(meta.code),
            None => None,
        }
    }
}

/// Lex `src` into tokens. The result always ends with one `Eof` token and
/// satisfies the lossless law: see [`concat()`].
#[must_use]
pub fn lex(src: &str) -> Vec<Token> {
    let mut lexer = Lexer {
        src,
        bytes: src.as_bytes(),
        pos: 0,
        tokens: Vec::new(),
        pending: Vec::new(),
    };
    lexer.run();
    lexer.tokens
}

/// Reassemble the source from a token stream (the lossless law).
#[must_use]
pub fn concat(tokens: &[Token]) -> String {
    let mut out = String::new();
    for token in tokens {
        for trivia in &token.leading {
            out.push_str(&trivia.text);
        }
        out.push_str(&token.text);
    }
    out
}

/// Cursor state for one [`lex`] call.
///
/// Trivia is buffered in `pending` until the next token is pushed, which is
/// how every piece of trivia becomes leading trivia of the token after it.
struct Lexer<'a> {
    /// The whole input.
    src: &'a str,
    /// `src` as bytes; the lexer dispatches on ASCII bytes.
    bytes: &'a [u8],
    /// Byte offset of the cursor; always on a UTF-8 char boundary between
    /// steps.
    pos: usize,
    /// Tokens produced so far.
    tokens: Vec<Token>,
    /// Trivia seen since the last token, waiting to be attached as the next
    /// token's leading trivia.
    pending: Vec<Trivia>,
}

/// Whether `b` may start an identifier: an ASCII letter or `_`.
const fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

/// Whether `b` may continue an identifier: an ASCII letter, digit or `_`.
/// A `-` between two alphanumerics is handled by
/// [`Lexer::consume_ident_body`], not here.
const fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

impl Lexer<'_> {
    /// The byte at the cursor, or `None` at end of input.
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    /// The byte `offset` bytes past the cursor, or `None` past the end.
    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    /// The source text in `start..end` as an owned string; empty if the
    /// range is out of bounds or not on char boundaries.
    fn text(&self, start: usize, end: usize) -> String {
        self.src.get(start..end).unwrap_or_default().to_owned()
    }

    /// Lex the whole input: alternate trivia and tokens until the end, then
    /// push `Eof`, which takes any trailing trivia. Guarantees progress on
    /// every token so malformed input cannot loop.
    fn run(&mut self) {
        while self.pos < self.bytes.len() {
            let start = self.pos;
            if self.lex_trivia() {
                continue;
            }
            let kind = self.lex_token();
            let end = self.pos;
            if end == start {
                // Defensive: never loop without progress. Consume one char.
                self.pos = self.next_char_boundary(start);
            }
            let end = self.pos;
            self.push(kind, start, end);
        }
        let end = self.pos;
        self.push(TokenKind::Eof, end, end);
    }

    /// Push a token for `start..end`, attaching all pending trivia as its
    /// leading trivia.
    fn push(&mut self, kind: TokenKind, start: usize, end: usize) {
        let leading = std::mem::take(&mut self.pending);
        let text = self.text(start, end);
        let unescaped = (kind == TokenKind::Ident)
            .then(|| text.strip_prefix('`').and_then(|t| t.strip_suffix('`')))
            .flatten()
            .filter(|inner| inner.contains("``"))
            .map(|inner| inner.replace("``", "`").into_boxed_str());
        self.tokens.push(Token {
            kind,
            text,
            span: Span::new(start, end),
            leading,
            unescaped,
        });
    }

    /// The offset just past the UTF-8 character starting at `from`, clamped
    /// to the input length.
    fn next_char_boundary(&self, from: usize) -> usize {
        let mut end = from + 1;
        while end < self.bytes.len() && !self.src.is_char_boundary(end) {
            end += 1;
        }
        end.min(self.bytes.len())
    }

    /// Consume one piece of trivia if the cursor is on one. Returns whether
    /// anything was consumed. An unterminated block comment is an error
    /// token, not trivia, so it is left to [`Self::lex_token`].
    fn lex_trivia(&mut self) -> bool {
        let start = self.pos;
        match (self.peek(), self.peek_at(1)) {
            (Some(b' ' | b'\t' | b'\n' | b'\r'), _) => {
                while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
                    self.pos += 1;
                }
                self.push_trivia(TriviaKind::Whitespace, start);
                true
            }
            (Some(b'/'), Some(b'/')) => {
                let kind = if self.peek_at(2) == Some(b'/') {
                    TriviaKind::DocComment
                } else {
                    TriviaKind::LineComment
                };
                while !matches!(self.peek(), None | Some(b'\n' | b'\r')) {
                    self.pos = self.next_char_boundary(self.pos);
                }
                self.push_trivia(kind, start);
                true
            }
            (Some(b'/'), Some(b'*')) => {
                if let Some(close) = self.find_from(start + 2, b"*/") {
                    self.pos = close + 2;
                    self.push_trivia(TriviaKind::BlockComment, start);
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    /// Buffer the trivia from `start` to the cursor in `pending`.
    fn push_trivia(&mut self, kind: TriviaKind, start: usize) {
        let end = self.pos;
        self.pending.push(Trivia {
            kind,
            text: self.text(start, end),
            span: Span::new(start, end),
        });
    }

    /// The first offset at or after `from` where `needle` occurs, or `None`.
    fn find_from(&self, from: usize, needle: &[u8]) -> Option<usize> {
        let hay = self.bytes.get(from..)?;
        hay.windows(needle.len())
            .position(|w| w == needle)
            .map(|i| from + i)
    }

    /// Lex one token starting at the cursor; returns its kind and advances.
    fn lex_token(&mut self) -> TokenKind {
        let Some(b) = self.peek() else {
            return TokenKind::Eof;
        };
        match b {
            b'"' => self.lex_string(),
            b'`' => self.lex_quoted_ident(),
            b'#' => self.lex_hash(),
            b'/' if self.peek_at(1) == Some(b'*') => {
                // Unterminated block comment: swallow to the end of input.
                self.pos = self.bytes.len();
                TokenKind::Error(ErrorKind::UnterminatedBlockComment)
            }
            b if b.is_ascii_digit() => self.lex_number(),
            b if is_ident_start(b) => self.lex_ident(),
            _ => self.lex_punct(),
        }
    }

    /// Lex a `"…"` string, honouring backslash escapes, or hand off to
    /// [`Self::lex_raw_string`] on `"""`. An unescaped newline or end of input before
    /// the closing quote yields an unterminated-string error token that stops
    /// before the line break.
    fn lex_string(&mut self) -> TokenKind {
        if self.peek_at(1) == Some(b'"') && self.peek_at(2) == Some(b'"') {
            return self.lex_raw_string(0);
        }
        self.pos += 1;
        loop {
            match self.peek() {
                None | Some(b'\n' | b'\r') => {
                    return TokenKind::Error(ErrorKind::UnterminatedString)
                }
                Some(b'\\') => {
                    self.pos += 1;
                    if self.peek().is_some() {
                        self.pos = self.next_char_boundary(self.pos);
                    }
                }
                Some(b'"') => {
                    self.pos += 1;
                    return TokenKind::Str;
                }
                Some(_) => self.pos = self.next_char_boundary(self.pos),
            }
        }
    }

    /// Lex a raw string that opens with `hashes` `#` characters and `"""`:
    /// `"""…"""`, or `#"""…"""#` and so on. It may span lines and has no
    /// escapes; it ends at the first `"""` followed by the same number of
    /// `#`, so a body containing `"""` is written with one more `#` than any
    /// `"""#…` run inside it. Without that closing delimiter the rest of the
    /// input becomes one error token.
    fn lex_raw_string(&mut self, hashes: usize) -> TokenKind {
        let start = self.pos;
        let mut close_delim = b"\"\"\"".to_vec();
        close_delim.resize(3 + hashes, b'#');
        if let Some(close) = self.find_from(start + hashes + 3, &close_delim) {
            self.pos = close + close_delim.len();
            TokenKind::RawStr
        } else {
            self.pos = self.bytes.len();
            TokenKind::Error(ErrorKind::UnterminatedRawString)
        }
    }

    /// Lex a backtick-quoted identifier. The token keeps its backticks; a
    /// doubled backtick inside is one literal backtick (```` `a``b` ```` names
    /// `` a`b ``). A line break or end of input before the closing backtick is
    /// an error.
    fn lex_quoted_ident(&mut self) -> TokenKind {
        self.pos += 1;
        loop {
            match self.peek() {
                None | Some(b'\n' | b'\r') => {
                    return TokenKind::Error(ErrorKind::UnterminatedQuotedIdent)
                }
                Some(b'`') if self.peek_at(1) == Some(b'`') => {
                    self.pos += 2;
                }
                Some(b'`') => {
                    self.pos += 1;
                    return TokenKind::Ident;
                }
                Some(_) => self.pos = self.next_char_boundary(self.pos),
            }
        }
    }

    /// Lex after `#`: exactly six hex digits not followed by an identifier
    /// character or `-` is a [`TokenKind::Color`]; `#` plus an identifier is
    /// a [`TokenKind::IdPin`]; one or more `#` then `"""` opens a hashed
    /// raw string ([`Self::lex_raw_string`]); anything else is a lone-hash
    /// error covering just the `#`.
    fn lex_hash(&mut self) -> TokenKind {
        let start = self.pos;
        let mut hashes = 0;
        while self.peek_at(hashes) == Some(b'#') {
            hashes += 1;
        }
        if (0..3).all(|i| self.peek_at(hashes + i) == Some(b'"')) {
            return self.lex_raw_string(hashes);
        }
        let hex_run = (1..=6)
            .take_while(|&i| self.peek_at(i).is_some_and(|b| b.is_ascii_hexdigit()))
            .count();
        let after_hex = self.peek_at(7);
        if hex_run == 6 && !after_hex.is_some_and(|b| is_ident_continue(b) || b == b'-') {
            self.pos = start + 7;
            return TokenKind::Color;
        }
        if self.peek_at(1).is_some_and(is_ident_start) {
            self.pos += 1;
            self.consume_ident_body();
            return TokenKind::IdPin;
        }
        self.pos += 1;
        TokenKind::Error(ErrorKind::LoneHash)
    }

    /// Advance over identifier characters, including a `-` that sits between
    /// the previous character and an ASCII alphanumeric.
    fn consume_ident_body(&mut self) {
        while let Some(b) = self.peek() {
            let joins = b == b'-' && self.peek_at(1).is_some_and(|n| n.is_ascii_alphanumeric());
            if is_ident_continue(b) || joins {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    /// Lex an identifier and classify it as [`TokenKind::Keyword`] when it is
    /// a reserved word, else [`TokenKind::Ident`]. Contextual words stay
    /// identifiers.
    fn lex_ident(&mut self) -> TokenKind {
        let start = self.pos;
        self.consume_ident_body();
        let word = self.src.get(start..self.pos).unwrap_or_default();
        if keywords::is_reserved(word) {
            TokenKind::Keyword
        } else {
            TokenKind::Ident
        }
    }

    /// Lex digits as an `Int`, a `Float` when a `.` is followed by a digit,
    /// or a `Duration` when a single `d`, `h`, `m` or `s` follows that is not
    /// itself the start of a longer word.
    fn lex_number(&mut self) -> TokenKind {
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.pos += 1;
        }
        if self.peek() == Some(b'.') && self.peek_at(1).is_some_and(|b| b.is_ascii_digit()) {
            self.pos += 1;
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
            return TokenKind::Float;
        }
        if matches!(self.peek(), Some(b'd' | b'h' | b'm' | b's'))
            && !self.peek_at(1).is_some_and(is_ident_continue)
        {
            self.pos += 1;
            return TokenKind::Duration;
        }
        TokenKind::Int
    }

    /// Lex a two-byte operator (`->`, `==`, `!=`, `<=`, `>=`) or a one-byte
    /// punctuation mark. Any other character becomes an unexpected-character
    /// error token spanning that one character.
    fn lex_punct(&mut self) -> TokenKind {
        const TWO: &[&[u8; 2]] = &[b"->", b"==", b"!=", b"<=", b">="];
        const ONE: &[u8] = b"{}()[],:=<>+-*/.!";
        if let (Some(a), Some(b)) = (self.peek(), self.peek_at(1)) {
            if TWO.iter().any(|p| p[0] == a && p[1] == b) {
                self.pos += 2;
                return TokenKind::Punct;
            }
        }
        if self.peek().is_some_and(|b| ONE.contains(&b)) {
            self.pos += 1;
            return TokenKind::Punct;
        }
        self.pos = self.next_char_boundary(self.pos);
        TokenKind::Error(ErrorKind::UnexpectedChar)
    }
}

/// Line and column lookup for diagnostics (1-based, columns in bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineIndex {
    /// Byte offset at which each line starts; the first entry is `0`.
    line_starts: Vec<usize>,
}

impl LineIndex {
    /// Build the index for `src`. CRLF and LF both end a line.
    #[must_use]
    pub fn new(src: &str) -> Self {
        let mut line_starts = vec![0];
        for (i, b) in src.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(i + 1);
            }
        }
        Self { line_starts }
    }

    /// The 1-based line and byte column of a byte offset.
    #[must_use]
    pub fn line_col(&self, offset: usize) -> (usize, usize) {
        let line = match self.line_starts.binary_search(&offset) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        let start = self.line_starts.get(line).copied().unwrap_or(0);
        (line + 1, offset.saturating_sub(start) + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn kinds(src: &str) -> Vec<(TokenKind, String)> {
        lex(src)
            .into_iter()
            .filter(|t| t.kind != TokenKind::Eof)
            .map(|t| (t.kind, t.text))
            .collect()
    }

    #[test]
    fn a_doubled_backtick_in_a_quoted_name_is_one_backtick() {
        let tokens = lex("`a``b` `` `````` x");
        let names: Vec<(TokenKind, &str)> = tokens
            .iter()
            .filter(|t| t.kind != TokenKind::Eof)
            .map(|t| (t.kind, t.name()))
            .collect();
        assert_eq!(
            names,
            vec![
                (TokenKind::Ident, "a`b"),
                (TokenKind::Ident, ""),
                (TokenKind::Ident, "``"),
                (TokenKind::Ident, "x"),
            ]
        );
        assert_eq!(
            kinds("`a``").first().map(|k| k.0),
            Some(TokenKind::Error(ErrorKind::UnterminatedQuotedIdent))
        );
    }

    #[test]
    fn a_hashed_raw_string_ends_at_its_own_fence() {
        let got = kinds("js #\"\"\"a \"\"\" b\"\"\"# x");
        assert_eq!(
            got.get(1),
            Some(&(TokenKind::RawStr, "#\"\"\"a \"\"\" b\"\"\"#".to_owned()))
        );
        assert_eq!(got.get(2).map(|k| k.1.as_str()), Some("x"));
        let two = kinds("##\"\"\"a\"\"\"#b\"\"\"##");
        assert_eq!(
            two,
            vec![(TokenKind::RawStr, "##\"\"\"a\"\"\"#b\"\"\"##".to_owned())]
        );
        let open = kinds("#\"\"\"a\"\"\"");
        assert_eq!(
            open.first().map(|k| k.0),
            Some(TokenKind::Error(ErrorKind::UnterminatedRawString))
        );
        // A lone `#` before an ordinary string is still the lone-hash error.
        assert_eq!(
            kinds("#\"a\"").first().map(|k| k.0),
            Some(TokenKind::Error(ErrorKind::LoneHash))
        );
    }

    #[test]
    fn literals_from_the_spec_example() {
        let src =
            "app crm \"Sales Pipeline\" { tier free brand primary #4f46e5 mode system spec 2.0 }";
        let got = kinds(src);
        assert_eq!(got.first().map(|k| k.0), Some(TokenKind::Keyword));
        assert!(got
            .iter()
            .any(|(k, t)| *k == TokenKind::Str && t == "\"Sales Pipeline\""));
        assert!(got
            .iter()
            .any(|(k, t)| *k == TokenKind::Color && t == "#4f46e5"));
        assert!(got
            .iter()
            .any(|(k, t)| *k == TokenKind::Float && t == "2.0"));
        assert!(got
            .iter()
            .any(|(k, t)| *k == TokenKind::Ident && t == "tier"));
    }

    #[test]
    fn punctuation_arrows_durations_pins_and_raw_strings() {
        let got = kinds("qualify: Contacted -> Qualified requires company, file != 90d #leads-main \"\"\"js\nbody\"\"\" <= >= == !");
        let texts: Vec<&str> = got.iter().map(|(_, t)| t.as_str()).collect();
        assert!(texts.contains(&"->"));
        assert!(texts.contains(&"!="));
        assert!(texts.contains(&"<="));
        assert!(texts.contains(&"=="));
        assert!(got
            .iter()
            .any(|(k, t)| *k == TokenKind::Duration && t == "90d"));
        assert!(got
            .iter()
            .any(|(k, t)| *k == TokenKind::IdPin && t == "#leads-main"));
        assert!(got
            .iter()
            .any(|(k, t)| *k == TokenKind::RawStr && t == "\"\"\"js\nbody\"\"\""));
        assert!(got
            .iter()
            .any(|(k, t)| *k == TokenKind::Keyword && t == "requires"));
    }

    #[test]
    fn kebab_identifiers_and_dotted_paths() {
        assert_eq!(
            kinds("lead-detail"),
            vec![(TokenKind::Ident, "lead-detail".to_owned())]
        );
        assert_eq!(kinds("a - b").len(), 3);
        assert_eq!(kinds("a-b").len(), 1);
        let got = kinds("acme.order-tracker");
        assert_eq!(got.len(), 3);
        assert!(got
            .get(1)
            .is_some_and(|(k, t)| *k == TokenKind::Punct && t == "."));
    }

    #[test]
    fn backtick_quoted_identifiers_escape_keywords() {
        let toks = lex("`sort` sort");
        let first = toks
            .first()
            .map(|t| (t.kind, t.name().to_owned(), t.is_word("sort")));
        assert_eq!(first, Some((TokenKind::Ident, "sort".to_owned(), false)));
        let second = toks.get(1).map(|t| (t.kind, t.is_word("sort")));
        assert_eq!(second, Some((TokenKind::Keyword, true)));
    }

    #[test]
    fn trivia_attaches_forward_and_trailing_trivia_goes_to_eof() {
        let toks = lex("// lead\n/// doc\napp /* mid */ x   ");
        let app = toks.first();
        let leading: Vec<TriviaKind> = app
            .map(|t| t.leading.iter().map(|tr| tr.kind).collect())
            .unwrap_or_default();
        assert_eq!(
            leading,
            vec![
                TriviaKind::LineComment,
                TriviaKind::Whitespace,
                TriviaKind::DocComment,
                TriviaKind::Whitespace
            ]
        );
        let x = toks.get(1);
        assert!(x.is_some_and(|t| t
            .leading
            .iter()
            .any(|tr| tr.kind == TriviaKind::BlockComment)));
        let eof = toks.last();
        assert!(eof.is_some_and(|t| t.kind == TokenKind::Eof && t.leading.len() == 1));
    }

    #[test]
    fn error_tokens_carry_their_bytes_and_codes() {
        let toks = lex("\"open\nnext ; /* never");
        let codes: Vec<&str> = toks.iter().filter_map(Token::error_code).collect();
        assert_eq!(
            codes,
            vec![
                "syntax/unterminated-string",
                "syntax/unexpected-character",
                "syntax/unterminated-block-comment"
            ]
        );
        assert_eq!(concat(&toks), "\"open\nnext ; /* never");
        let lone = lex("# x");
        assert!(lone
            .first()
            .is_some_and(|t| t.error_code() == Some("syntax/lone-hash")));
    }

    #[test]
    fn lossless_on_awkward_fixtures() {
        for src in [
            "",
            "\t",
            "app x \"x\" {}\r\n  entity Y {}\r\n",
            "  // trailing   \n\n\n",
            "entity Ünïcödé \"名前\" { a: text // 注释\n }",
            "\"unterminated",
            "\"\"\"unterminated raw",
            "`unterminated",
        ] {
            assert_eq!(concat(&lex(src)), src);
        }
    }

    #[test]
    fn line_index_handles_crlf() {
        let idx = LineIndex::new("ab\r\ncd\nef");
        assert_eq!(idx.line_col(0), (1, 1));
        assert_eq!(idx.line_col(4), (2, 1));
        assert_eq!(idx.line_col(5), (2, 2));
        assert_eq!(idx.line_col(7), (3, 1));
    }

    proptest! {
        #[test]
        fn lexing_is_lossless_and_total(src in "\\PC*") {
            let toks = lex(&src);
            prop_assert_eq!(concat(&toks), src.clone());
            prop_assert_eq!(toks.last().map(|t| t.kind), Some(TokenKind::Eof));
        }

        #[test]
        fn lexing_is_lossless_on_grammar_like_input(src in "([a-z_#`\"/*\\-{}():,.=!<>0-9 \\n\\r\\t]|->|//|/\\*|\\*/){0,64}") {
            let toks = lex(&src);
            prop_assert_eq!(concat(&toks), src.clone());
        }
    }
}
