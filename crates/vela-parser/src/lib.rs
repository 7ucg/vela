//! Vela parser — tokens into an AST (v0.1 subset, ADR 0004).
//!
//! Recursive descent for items/statements, precedence-climbing for expressions.
//! Deferred for M1 (parsed-and-rejected or simply not offered): user generics,
//! traits, `impl` blocks, `async`/`await`, map literals, field punning,
//! string interpolation. Stdlib functions stand in for methods/maps.

use vela_ast::*;
use vela_lexer::{lex, Tok, Token};

#[derive(Clone, Debug, PartialEq)]
pub struct ParseError {
    pub msg: String,
    pub span: Span,
}

type PResult<T> = Result<T, ParseError>;

/// Parse a whole program. Collects lexer + parser errors; returns all of them.
pub fn parse(src: &str) -> Result<Program, Vec<ParseError>> {
    let (tokens, lex_errs) = lex(src);
    let mut errors: Vec<ParseError> = lex_errs
        .into_iter()
        .map(|e| ParseError {
            msg: e.msg,
            span: e.span,
        })
        .collect();
    let mut p = Parser {
        tokens,
        pos: 0,
        no_struct: false,
    };
    let mut items = Vec::new();
    while !p.at(&Tok::Eof) {
        match p.item() {
            Ok(it) => items.push(it),
            Err(e) => {
                errors.push(e);
                p.sync();
            }
        }
    }
    if errors.is_empty() {
        Ok(Program { items })
    } else {
        Err(errors)
    }
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    no_struct: bool, // disable struct-literal detection (condition position)
}

impl Parser {
    fn peek(&self) -> Tok {
        self.tokens[self.pos].kind.clone()
    }
    fn peek_span(&self) -> Span {
        self.tokens[self.pos].span
    }
    fn at(&self, t: &Tok) -> bool {
        &self.tokens[self.pos].kind == t
    }
    fn bump(&mut self) -> Token {
        let t = self.tokens[self.pos].clone();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        t
    }
    fn eat(&mut self, t: &Tok) -> bool {
        if self.at(t) {
            self.bump();
            true
        } else {
            false
        }
    }
    fn err<T>(&self, msg: impl Into<String>) -> PResult<T> {
        Err(ParseError {
            msg: msg.into(),
            span: self.peek_span(),
        })
    }
    fn expect(&mut self, t: Tok, what: &str) -> PResult<Span> {
        if self.at(&t) {
            Ok(self.bump().span)
        } else {
            self.err(format!("expected {what}, found {:?}", self.peek()))
        }
    }
    fn expect_ident(&mut self, what: &str) -> PResult<(String, Span)> {
        match self.peek() {
            Tok::Ident(name) => {
                let s = self.bump().span;
                Ok((name, s))
            }
            other => self.err(format!("expected {what}, found {other:?}")),
        }
    }

    /// Error recovery: skip to the next likely item/statement boundary.
    fn sync(&mut self) {
        // always make progress
        if !self.at(&Tok::Eof) {
            self.bump();
        }
        while !self.at(&Tok::Eof) {
            if matches!(
                self.peek(),
                Tok::Fn | Tok::Struct | Tok::Enum | Tok::Use | Tok::Pub | Tok::Let | Tok::Return
            ) {
                break;
            }
            self.bump();
        }
    }

    // ---- items -------------------------------------------------------------

    fn item(&mut self) -> PResult<Item> {
        match self.peek() {
            Tok::Async | Tok::Await => {
                self.err("`async`/`await` are reserved but not in v0.1 (ADR 0004)")
            }
            Tok::Trait => self.err("`trait` is reserved but not in v0.1 (ADR 0004)"),
            Tok::Impl => self.err("`impl` blocks are not in the M1 subset yet"),
            Tok::Pub => {
                self.bump();
                match self.peek() {
                    Tok::Fn => self.fn_decl(true).map(Item::Fn),
                    Tok::Struct => self.struct_decl(true).map(Item::Struct),
                    Tok::Enum => self.enum_decl(true).map(Item::Enum),
                    _ => self.err("`pub` must be followed by fn, struct or enum"),
                }
            }
            Tok::Fn => self.fn_decl(false).map(Item::Fn),
            Tok::Struct => self.struct_decl(false).map(Item::Struct),
            Tok::Enum => self.enum_decl(false).map(Item::Enum),
            Tok::Use => self.use_decl().map(Item::Use),
            _ => self.stmt().map(Item::Stmt), // script-style top-level statement
        }
    }

    fn fn_decl(&mut self, is_pub: bool) -> PResult<FnDecl> {
        let start = self.expect(Tok::Fn, "`fn`")?;
        let (name, _) = self.expect_ident("function name")?;
        self.expect(Tok::LParen, "`(`")?;
        let mut params = Vec::new();
        while !self.at(&Tok::RParen) {
            params.push(self.param()?);
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect(Tok::RParen, "`)`")?;
        let ret = if self.eat(&Tok::Arrow) {
            Some(self.ty()?)
        } else {
            None
        };
        let body = self.block()?;
        let span = start.to(body.span);
        Ok(FnDecl {
            name,
            params,
            ret,
            body,
            is_pub,
            span,
        })
    }

    fn param(&mut self) -> PResult<Param> {
        let (name, nspan) = self.expect_ident("parameter name")?;
        let ty = if self.eat(&Tok::Colon) {
            Some(self.ty()?)
        } else {
            None
        };
        let default = if self.eat(&Tok::Eq) {
            Some(self.expr()?)
        } else {
            None
        };
        let span = nspan.to(self.tokens[self.pos.saturating_sub(1)].span);
        Ok(Param {
            name,
            ty,
            default,
            span,
        })
    }

    fn struct_decl(&mut self, is_pub: bool) -> PResult<StructDecl> {
        let start = self.expect(Tok::Struct, "`struct`")?;
        let (name, _) = self.expect_ident("struct name")?;
        self.expect(Tok::LBrace, "`{`")?;
        let mut fields = Vec::new();
        while !self.at(&Tok::RBrace) && !self.at(&Tok::Eof) {
            let (fname, fspan) = self.expect_ident("field name")?;
            self.expect(Tok::Colon, "`:`")?;
            let ty = self.ty()?;
            let span = fspan.to(self.tokens[self.pos.saturating_sub(1)].span);
            fields.push(Field {
                name: fname,
                ty,
                span,
            });
            self.eat(&Tok::Comma);
        }
        let end = self.expect(Tok::RBrace, "`}`")?;
        Ok(StructDecl {
            name,
            fields,
            is_pub,
            span: start.to(end),
        })
    }

    fn enum_decl(&mut self, is_pub: bool) -> PResult<EnumDecl> {
        let start = self.expect(Tok::Enum, "`enum`")?;
        let (name, _) = self.expect_ident("enum name")?;
        self.expect(Tok::LBrace, "`{`")?;
        let mut variants = Vec::new();
        while !self.at(&Tok::RBrace) && !self.at(&Tok::Eof) {
            let (vname, vspan) = self.expect_ident("variant name")?;
            let mut payload = Vec::new();
            if self.eat(&Tok::LParen) {
                while !self.at(&Tok::RParen) {
                    payload.push(self.ty()?);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(Tok::RParen, "`)`")?;
            }
            let span = vspan.to(self.tokens[self.pos.saturating_sub(1)].span);
            variants.push(Variant {
                name: vname,
                payload,
                span,
            });
            self.eat(&Tok::Comma);
        }
        let end = self.expect(Tok::RBrace, "`}`")?;
        Ok(EnumDecl {
            name,
            variants,
            is_pub,
            span: start.to(end),
        })
    }

    fn use_decl(&mut self) -> PResult<UsePath> {
        let start = self.expect(Tok::Use, "`use`")?;
        let mut segments = Vec::new();
        let (first, _) = self.expect_ident("module name")?;
        segments.push(first);
        let mut names = Vec::new();
        while self.eat(&Tok::Dot) {
            if self.eat(&Tok::LBrace) {
                while !self.at(&Tok::RBrace) {
                    let (n, _) = self.expect_ident("imported name")?;
                    names.push(n);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(Tok::RBrace, "`}`")?;
                break;
            }
            let (seg, _) = self.expect_ident("module segment")?;
            segments.push(seg);
        }
        let end = self.tokens[self.pos.saturating_sub(1)].span;
        Ok(UsePath {
            segments,
            names,
            span: start.to(end),
        })
    }

    // ---- types -------------------------------------------------------------

    fn ty(&mut self) -> PResult<Type> {
        if self.at(&Tok::LParen) {
            let start = self.bump().span;
            if self.at(&Tok::RParen) {
                let end = self.bump().span;
                return Ok(Type::Unit(start.to(end)));
            }
            let mut items = vec![self.ty()?];
            let mut is_tuple = false;
            while self.eat(&Tok::Comma) {
                is_tuple = true;
                if self.at(&Tok::RParen) {
                    break;
                }
                items.push(self.ty()?);
            }
            let end = self.expect(Tok::RParen, "`)`")?;
            return Ok(if is_tuple {
                Type::Tuple(items, start.to(end))
            } else {
                items.into_iter().next().unwrap()
            });
        }
        let (name, nspan) = self.expect_ident("type")?;
        if self.at(&Tok::Lt) {
            self.bump();
            let mut args = Vec::new();
            while !self.at(&Tok::Gt) {
                args.push(self.ty()?);
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            let end = self.expect(Tok::Gt, "`>`")?;
            Ok(Type::App(name, args, nspan.to(end)))
        } else {
            Ok(Type::Name(name, nspan))
        }
    }

    // ---- statements & blocks ----------------------------------------------

    fn block(&mut self) -> PResult<Block> {
        let start = self.expect(Tok::LBrace, "`{`")?;
        let mut stmts = Vec::new();
        let mut tail = None;
        while !self.at(&Tok::RBrace) && !self.at(&Tok::Eof) {
            if matches!(self.peek(), Tok::Let | Tok::Return | Tok::While | Tok::For) {
                stmts.push(self.stmt()?);
            } else {
                let e = self.expr()?;
                if self.at(&Tok::RBrace) {
                    tail = Some(Box::new(e));
                    break;
                }
                stmts.push(Stmt::Expr(e));
            }
        }
        let end = self.expect(Tok::RBrace, "`}`")?;
        Ok(Block {
            stmts,
            tail,
            span: start.to(end),
        })
    }

    fn stmt(&mut self) -> PResult<Stmt> {
        match self.peek() {
            Tok::Let => {
                let start = self.bump().span;
                let is_mut = self.eat(&Tok::Mut);
                let (name, _) = self.expect_ident("binding name")?;
                let ty = if self.eat(&Tok::Colon) {
                    Some(self.ty()?)
                } else {
                    None
                };
                self.expect(Tok::Eq, "`=`")?;
                let value = self.expr()?;
                let span = start.to(value.span());
                Ok(Stmt::Let {
                    name,
                    is_mut,
                    ty,
                    value,
                    span,
                })
            }
            Tok::Return => {
                let start = self.bump().span;
                let value = if self.at(&Tok::RBrace) || self.at(&Tok::Eof) {
                    None
                } else {
                    Some(self.expr()?)
                };
                let end = value.as_ref().map(|e| e.span()).unwrap_or(start);
                Ok(Stmt::Return {
                    value,
                    span: start.to(end),
                })
            }
            Tok::While => {
                let start = self.bump().span;
                let cond = self.cond_expr()?;
                let body = self.block()?;
                Ok(Stmt::While {
                    cond,
                    body: body.clone(),
                    span: start.to(body.span),
                })
            }
            Tok::For => {
                let start = self.bump().span;
                let (var, _) = self.expect_ident("loop variable")?;
                self.expect(Tok::In, "`in`")?;
                let iter = self.cond_expr()?;
                let body = self.block()?;
                Ok(Stmt::For {
                    var,
                    iter,
                    body: body.clone(),
                    span: start.to(body.span),
                })
            }
            _ => Ok(Stmt::Expr(self.expr()?)),
        }
    }

    /// Expression in condition/iterator position: struct literals disabled so
    /// `if x { … }` and `for i in xs { … }` parse correctly.
    fn cond_expr(&mut self) -> PResult<Expr> {
        let saved = self.no_struct;
        self.no_struct = true;
        let e = self.expr();
        self.no_struct = saved;
        e
    }

    // ---- expressions -------------------------------------------------------

    fn expr(&mut self) -> PResult<Expr> {
        let lhs = self.bin_expr(0)?;
        if self.at(&Tok::Eq) {
            self.bump();
            let rhs = self.expr()?; // right-associative
            let span = lhs.span().to(rhs.span());
            return Ok(Expr::Assign {
                target: Box::new(lhs),
                value: Box::new(rhs),
                span,
            });
        }
        Ok(lhs)
    }

    fn bin_expr(&mut self, min_bp: u8) -> PResult<Expr> {
        let mut lhs = self.unary()?;
        while let Some((op, bp)) = infix(&self.peek()) {
            if bp < min_bp {
                break;
            }
            self.bump();
            let rhs = self.bin_expr(bp + 1)?; // left-associative
            let span = lhs.span().to(rhs.span());
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                span,
            };
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> PResult<Expr> {
        let (op, start) = match self.peek() {
            Tok::Minus => (UnOp::Neg, self.bump().span),
            Tok::Bang => (UnOp::Not, self.bump().span),
            _ => return self.postfix(),
        };
        let expr = self.unary()?;
        let span = start.to(expr.span());
        Ok(Expr::Unary {
            op,
            expr: Box::new(expr),
            span,
        })
    }

    fn postfix(&mut self) -> PResult<Expr> {
        let mut e = self.primary()?;
        loop {
            match self.peek() {
                Tok::LParen => {
                    self.bump();
                    let mut args = Vec::new();
                    while !self.at(&Tok::RParen) {
                        args.push(self.arg()?);
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                    let end = self.expect(Tok::RParen, "`)`")?;
                    let span = e.span().to(end);
                    e = Expr::Call {
                        callee: Box::new(e),
                        args,
                        span,
                    };
                }
                Tok::Dot => {
                    self.bump();
                    let (name, nspan) = self.expect_ident("field or method name")?;
                    let span = e.span().to(nspan);
                    e = Expr::Field {
                        base: Box::new(e),
                        name,
                        span,
                    };
                }
                Tok::LBracket => {
                    self.bump();
                    let index = self.expr()?;
                    let end = self.expect(Tok::RBracket, "`]`")?;
                    let span = e.span().to(end);
                    e = Expr::Index {
                        base: Box::new(e),
                        index: Box::new(index),
                        span,
                    };
                }
                Tok::Question => {
                    let end = self.bump().span;
                    let span = e.span().to(end);
                    e = Expr::Try {
                        expr: Box::new(e),
                        span,
                    };
                }
                _ => break,
            }
        }
        Ok(e)
    }

    fn arg(&mut self) -> PResult<Arg> {
        // named argument: `name: expr` (but not `::` and not a bare ident expr)
        if let Tok::Ident(name) = self.peek() {
            if self.tokens.get(self.pos + 1).map(|t| &t.kind) == Some(&Tok::Colon) {
                self.bump(); // name
                self.bump(); // :
                let value = self.expr()?;
                return Ok(Arg {
                    name: Some(name),
                    value,
                });
            }
        }
        Ok(Arg {
            name: None,
            value: self.expr()?,
        })
    }

    fn primary(&mut self) -> PResult<Expr> {
        let tok = self.peek();
        let span = self.peek_span();
        match tok {
            Tok::Int(n) => {
                self.bump();
                Ok(Expr::Int(n, span))
            }
            Tok::Float(f) => {
                self.bump();
                Ok(Expr::Float(f, span))
            }
            Tok::Str(s) => {
                self.bump();
                Ok(Expr::Str(s, span))
            }
            Tok::Char(c) => {
                self.bump();
                Ok(Expr::Char(c, span))
            }
            Tok::True => {
                self.bump();
                Ok(Expr::Bool(true, span))
            }
            Tok::False => {
                self.bump();
                Ok(Expr::Bool(false, span))
            }
            Tok::Ident(name) => {
                self.bump();
                if !self.no_struct && self.at(&Tok::LBrace) {
                    self.struct_lit(name, span)
                } else {
                    Ok(Expr::Ident(name, span))
                }
            }
            Tok::LParen => {
                self.bump();
                if self.at(&Tok::RParen) {
                    let end = self.bump().span;
                    return Ok(Expr::Tuple {
                        items: vec![],
                        span: span.to(end),
                    });
                }
                let first = self.expr()?;
                if self.at(&Tok::Comma) {
                    let mut items = vec![first];
                    while self.eat(&Tok::Comma) {
                        if self.at(&Tok::RParen) {
                            break;
                        }
                        items.push(self.expr()?);
                    }
                    let end = self.expect(Tok::RParen, "`)`")?;
                    Ok(Expr::Tuple {
                        items,
                        span: span.to(end),
                    })
                } else {
                    self.expect(Tok::RParen, "`)`")?;
                    Ok(first)
                }
            }
            Tok::LBracket => {
                self.bump();
                let mut items = Vec::new();
                while !self.at(&Tok::RBracket) {
                    items.push(self.expr()?);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                let end = self.expect(Tok::RBracket, "`]`")?;
                Ok(Expr::List {
                    items,
                    span: span.to(end),
                })
            }
            Tok::LBrace => {
                if self.looks_like_map() {
                    self.map_lit()
                } else {
                    Ok(Expr::Block(self.block()?))
                }
            }
            Tok::If => self.if_expr(),
            Tok::Match => self.match_expr(),
            Tok::Pipe | Tok::OrOr => self.closure(),
            Tok::Async | Tok::Await => {
                self.err("`async`/`await` are reserved but not in v0.1 (ADR 0004)")
            }
            other => self.err(format!("expected an expression, found {other:?}")),
        }
    }

    fn struct_lit(&mut self, name: String, start: Span) -> PResult<Expr> {
        self.expect(Tok::LBrace, "`{`")?;
        let mut fields = Vec::new();
        while !self.at(&Tok::RBrace) && !self.at(&Tok::Eof) {
            let (fname, _) = self.expect_ident("field name")?;
            self.expect(Tok::Colon, "`:`")?;
            let value = self.expr()?;
            fields.push((fname, value));
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        let end = self.expect(Tok::RBrace, "`}`")?;
        Ok(Expr::StructLit {
            name,
            fields,
            span: start.to(end),
        })
    }

    /// Lookahead from a `{` to decide map literal vs block. A map literal has a
    /// `:` at bracket-depth 0 before the matching `}`; a block starts with a
    /// statement keyword or a `;`, or closes with no top-level `:` (incl. `{}`).
    fn looks_like_map(&self) -> bool {
        match self.tokens.get(self.pos + 1).map(|t| &t.kind) {
            Some(Tok::Let | Tok::Return | Tok::While | Tok::For) | Some(Tok::RBrace) | None => {
                return false
            }
            _ => {}
        }
        let mut depth: i32 = 0;
        let mut i = self.pos + 1;
        while let Some(t) = self.tokens.get(i) {
            match &t.kind {
                Tok::LBrace | Tok::LParen | Tok::LBracket => depth += 1,
                Tok::RParen | Tok::RBracket => depth -= 1,
                Tok::RBrace => {
                    if depth == 0 {
                        return false;
                    }
                    depth -= 1;
                }
                Tok::Semi if depth == 0 => return false,
                Tok::Colon if depth == 0 => return true,
                Tok::Eof => return false,
                _ => {}
            }
            i += 1;
        }
        false
    }

    fn map_lit(&mut self) -> PResult<Expr> {
        let start = self.expect(Tok::LBrace, "`{`")?;
        let mut entries = Vec::new();
        while !self.at(&Tok::RBrace) && !self.at(&Tok::Eof) {
            let key = self.expr()?;
            self.expect(Tok::Colon, "`:`")?;
            let value = self.expr()?;
            entries.push((key, value));
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        let end = self.expect(Tok::RBrace, "`}`")?;
        Ok(Expr::Map {
            entries,
            span: start.to(end),
        })
    }

    fn closure(&mut self) -> PResult<Expr> {
        let start = self.peek_span();
        let mut params = Vec::new();
        if self.eat(&Tok::OrOr) {
            // zero-arg closure `|| body`
        } else {
            self.expect(Tok::Pipe, "`|`")?;
            while !self.at(&Tok::Pipe) {
                let (name, nspan) = self.expect_ident("closure parameter")?;
                let ty = if self.eat(&Tok::Colon) {
                    Some(self.ty()?)
                } else {
                    None
                };
                params.push(Param {
                    name,
                    ty,
                    default: None,
                    span: nspan,
                });
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            self.expect(Tok::Pipe, "`|`")?;
        }
        let body = self.expr()?;
        let span = start.to(body.span());
        Ok(Expr::Closure {
            params,
            body: Box::new(body),
            span,
        })
    }

    fn if_expr(&mut self) -> PResult<Expr> {
        let start = self.expect(Tok::If, "`if`")?;
        let cond = self.cond_expr()?;
        let then = self.block()?;
        let els = if self.eat(&Tok::Else) {
            if self.at(&Tok::If) {
                Some(Box::new(self.if_expr()?))
            } else {
                Some(Box::new(Expr::Block(self.block()?)))
            }
        } else {
            None
        };
        let end = els.as_ref().map(|e| e.span()).unwrap_or(then.span);
        Ok(Expr::If {
            cond: Box::new(cond),
            then,
            els,
            span: start.to(end),
        })
    }

    fn match_expr(&mut self) -> PResult<Expr> {
        let start = self.expect(Tok::Match, "`match`")?;
        let scrutinee = self.cond_expr()?;
        self.expect(Tok::LBrace, "`{`")?;
        let mut arms = Vec::new();
        while !self.at(&Tok::RBrace) && !self.at(&Tok::Eof) {
            let pstart = self.peek_span();
            let pat = self.pattern()?;
            let guard = if self.eat(&Tok::If) {
                Some(self.expr()?)
            } else {
                None
            };
            self.expect(Tok::FatArrow, "`=>`")?;
            let body = self.expr()?;
            arms.push(Arm {
                pat,
                guard,
                span: pstart.to(body.span()),
                body,
            });
            self.eat(&Tok::Comma);
        }
        let end = self.expect(Tok::RBrace, "`}`")?;
        Ok(Expr::Match {
            scrutinee: Box::new(scrutinee),
            arms,
            span: start.to(end),
        })
    }

    fn pattern(&mut self) -> PResult<Pattern> {
        let span = self.peek_span();
        match self.peek() {
            Tok::Ident(name) if name == "_" => {
                self.bump();
                Ok(Pattern::Wildcard(span))
            }
            Tok::Ident(name) => {
                self.bump();
                // uppercase-initial → variant; otherwise a binding
                if name.chars().next().is_some_and(|c| c.is_uppercase()) {
                    let mut bindings = Vec::new();
                    if self.eat(&Tok::LParen) {
                        while !self.at(&Tok::RParen) {
                            bindings.push(self.pattern()?);
                            if !self.eat(&Tok::Comma) {
                                break;
                            }
                        }
                        self.expect(Tok::RParen, "`)`")?;
                    }
                    let end = self.tokens[self.pos.saturating_sub(1)].span;
                    Ok(Pattern::Variant {
                        name,
                        bindings,
                        span: span.to(end),
                    })
                } else {
                    Ok(Pattern::Bind(name, span))
                }
            }
            Tok::Int(n) => {
                self.bump();
                Ok(Pattern::Int(n, span))
            }
            Tok::Str(s) => {
                self.bump();
                Ok(Pattern::Str(s, span))
            }
            Tok::True => {
                self.bump();
                Ok(Pattern::Bool(true, span))
            }
            Tok::False => {
                self.bump();
                Ok(Pattern::Bool(false, span))
            }
            other => self.err(format!("expected a pattern, found {other:?}")),
        }
    }
}

/// Binary operator + precedence (higher binds tighter). Left-associative.
fn infix(t: &Tok) -> Option<(BinOp, u8)> {
    Some(match t {
        Tok::QuestionQuestion => (BinOp::Coalesce, 1),
        Tok::OrOr => (BinOp::Or, 2),
        Tok::AndAnd => (BinOp::And, 3),
        Tok::EqEq => (BinOp::Eq, 4),
        Tok::Ne => (BinOp::Ne, 4),
        Tok::Lt => (BinOp::Lt, 5),
        Tok::Le => (BinOp::Le, 5),
        Tok::Gt => (BinOp::Gt, 5),
        Tok::Ge => (BinOp::Ge, 5),
        Tok::Plus => (BinOp::Add, 6),
        Tok::Minus => (BinOp::Sub, 6),
        Tok::Star => (BinOp::Mul, 7),
        Tok::Slash => (BinOp::Div, 7),
        Tok::Percent => (BinOp::Mod, 7),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prog(src: &str) -> Program {
        parse(src).unwrap_or_else(|e| panic!("parse errors: {e:?}"))
    }
    fn expr_of(src: &str) -> Expr {
        // wrap in a fn so we parse one expression as the body tail
        let p = prog(&format!("fn main() {{ {src} }}"));
        match &p.items[0] {
            Item::Fn(f) => f.body.tail.as_deref().cloned().expect("tail expr"),
            _ => panic!("not a fn"),
        }
    }

    #[test]
    fn precedence() {
        // 1 + 2 * 3  ==  Add(1, Mul(2,3))
        match expr_of("1 + 2 * 3") {
            Expr::Binary {
                op: BinOp::Add,
                rhs,
                ..
            } => {
                assert!(matches!(*rhs, Expr::Binary { op: BinOp::Mul, .. }));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn assign_right_assoc() {
        match expr_of("a = b = c") {
            Expr::Assign { value, .. } => assert!(matches!(*value, Expr::Assign { .. })),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn fizzbuzz_parses() {
        let src = r#"
            fn main() {
                for n in range(1, 16) {
                    if n % 15 == 0 { print("FizzBuzz") }
                    else if n % 3 == 0 { print("Fizz") }
                    else if n % 5 == 0 { print("Buzz") }
                    else { print(to_str(n)) }
                }
            }
        "#;
        let p = prog(src);
        assert_eq!(p.items.len(), 1);
    }

    #[test]
    fn struct_and_field() {
        let p =
            prog("struct P { x: Float, y: Float }\nfn main() { let a = P { x: 1.0, y: 2.0 } a.x }");
        assert_eq!(p.items.len(), 2);
    }

    #[test]
    fn enum_and_match() {
        let src = r#"
            enum Shape { Circle(Float), Rect(Float, Float) }
            fn area(s: Shape) -> Float {
                match s {
                    Circle(r) => r,
                    Rect(w, h) => w,
                }
            }
        "#;
        let p = prog(src);
        assert_eq!(p.items.len(), 2);
    }

    #[test]
    fn closures() {
        assert!(matches!(expr_of("|x| x + 1"), Expr::Closure { .. }));
        assert!(matches!(expr_of("|| 0"), Expr::Closure { .. }));
        // higher-order: map(xs, |x| x * 2)
        assert!(matches!(expr_of("map(xs, |x| x * 2)"), Expr::Call { .. }));
    }

    #[test]
    fn try_and_coalesce() {
        assert!(matches!(expr_of("parse(s)?"), Expr::Try { .. }));
        match expr_of("a ?? b") {
            Expr::Binary {
                op: BinOp::Coalesce,
                ..
            } => {}
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn call_chain() {
        // a.b(c)[0]  → Index(Call(Field(a,b),[c]), 0)
        assert!(matches!(expr_of("a.b(c)[0]"), Expr::Index { .. }));
    }

    #[test]
    fn reserved_rejected() {
        assert!(parse("async fn f() {}").is_err());
        assert!(parse("trait T {}").is_err());
        assert!(parse("impl P {}").is_err());
    }

    #[test]
    fn malformed_syntax_errors_cleanly_with_a_span() {
        // Malformed input must come back as a ParseError (with a sane,
        // in-bounds span) — never a panic, never an Ok. Covers an unclosed
        // list, a binary op with no right-hand side, an unterminated fn body,
        // and a stray closing paren.
        for src in [
            "fn main() { [1, 2 }",
            "fn main() { 1 + }",
            "fn main() { ",
            "fn main() { ) }",
        ] {
            let errs = parse(src).expect_err(&format!("{src:?} should not parse"));
            assert!(!errs.is_empty(), "{src:?}: error list must be non-empty");
            for e in &errs {
                assert!(e.span.start <= e.span.end, "{src:?}: span start<=end");
                assert!(
                    e.span.end as usize <= src.len(),
                    "{src:?}: span within source bounds"
                );
                assert!(!e.msg.is_empty(), "{src:?}: message must not be empty");
            }
        }
    }

    #[test]
    fn map_vs_block_disambiguation() {
        // `:` at depth 0 → map literal
        assert!(matches!(expr_of(r#"{ "a": 1, "b": 2 }"#), Expr::Map { .. }));
        assert!(matches!(expr_of("{ k: 1 }"), Expr::Map { .. }));
        // no top-level `:` → block (incl. empty, and nested `:` inside a call)
        assert!(matches!(expr_of("{}"), Expr::Block(_)));
        assert!(matches!(expr_of("{ 1 + 2 }"), Expr::Block(_)));
        assert!(matches!(expr_of("{ f(a: 1) }"), Expr::Block(_)));
    }

    #[test]
    fn use_decl_names() {
        let p = prog("use math.vec.{Vec2, length}");
        match &p.items[0] {
            Item::Use(u) => {
                assert_eq!(u.segments, vec!["math", "vec"]);
                assert_eq!(u.names, vec!["Vec2", "length"]);
            }
            _ => panic!(),
        }
    }
}
