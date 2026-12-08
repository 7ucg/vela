//! Canonical source formatter: AST -> Vela source. Precedence-aware so output
//! re-parses to the same structure. `vela fmt` is built on this; the test
//! `fmt_is_idempotent` checks `fmt(parse(fmt(x))) == fmt(x)` over real files.
//!
//! Indentation is two spaces. Expressions are parenthesized only where operator
//! precedence or associativity requires it.

use crate::*;

const STEP: &str = "  ";

/// Format a whole program as canonical Vela source (ending in a newline).
pub fn format_program(p: &Program) -> String {
    let mut o = String::new();
    for (i, item) in p.items.iter().enumerate() {
        if i > 0 {
            o.push('\n');
        }
        item_(&mut o, item, 0);
        o.push('\n');
    }
    o
}

/// Render a function's signature only (no body): `fn name(params) -> Ret`,
/// with a leading `pub ` when public. For hover/docs — reuses the formatter's
/// param/type rendering so it matches canonical source.
pub fn format_signature(f: &FnDecl) -> String {
    let mut o = String::new();
    if f.is_pub {
        o.push_str("pub ");
    }
    o.push_str("fn ");
    o.push_str(&f.name);
    o.push('(');
    params(&mut o, &f.params, 0);
    o.push(')');
    if let Some(t) = &f.ret {
        o.push_str(" -> ");
        type_(&mut o, t);
    }
    o
}

fn indent(o: &mut String, depth: usize) {
    for _ in 0..depth {
        o.push_str(STEP);
    }
}

fn item_(o: &mut String, item: &Item, depth: usize) {
    match item {
        Item::Fn(f) => {
            if f.is_pub {
                o.push_str("pub ");
            }
            o.push_str("fn ");
            o.push_str(&f.name);
            o.push('(');
            params(o, &f.params, depth);
            o.push(')');
            if let Some(t) = &f.ret {
                o.push_str(" -> ");
                type_(o, t);
            }
            o.push(' ');
            block(o, &f.body, depth);
        }
        Item::Struct(s) => {
            if s.is_pub {
                o.push_str("pub ");
            }
            o.push_str("struct ");
            o.push_str(&s.name);
            o.push_str(" {\n");
            for field in &s.fields {
                indent(o, depth + 1);
                o.push_str(&field.name);
                o.push_str(": ");
                type_(o, &field.ty);
                o.push_str(",\n");
            }
            indent(o, depth);
            o.push('}');
        }
        Item::Enum(e) => {
            if e.is_pub {
                o.push_str("pub ");
            }
            o.push_str("enum ");
            o.push_str(&e.name);
            o.push_str(" {\n");
            for v in &e.variants {
                indent(o, depth + 1);
                o.push_str(&v.name);
                if !v.payload.is_empty() {
                    o.push('(');
                    for (i, t) in v.payload.iter().enumerate() {
                        if i > 0 {
                            o.push_str(", ");
                        }
                        type_(o, t);
                    }
                    o.push(')');
                }
                o.push_str(",\n");
            }
            indent(o, depth);
            o.push('}');
        }
        Item::Use(u) => {
            o.push_str("use ");
            o.push_str(&u.segments.join("."));
            if !u.names.is_empty() {
                o.push_str(".{");
                o.push_str(&u.names.join(", "));
                o.push('}');
            }
        }
        Item::Stmt(s) => stmt_(o, s, depth),
    }
}

fn params(o: &mut String, ps: &[Param], depth: usize) {
    for (i, p) in ps.iter().enumerate() {
        if i > 0 {
            o.push_str(", ");
        }
        o.push_str(&p.name);
        if let Some(t) = &p.ty {
            o.push_str(": ");
            type_(o, t);
        }
        if let Some(d) = &p.default {
            o.push_str(" = ");
            expr(o, d, depth);
        }
    }
}

fn type_(o: &mut String, t: &Type) {
    match t {
        Type::Name(n, _) => o.push_str(n),
        Type::App(n, args, _) => {
            o.push_str(n);
            o.push('<');
            for (i, a) in args.iter().enumerate() {
                if i > 0 {
                    o.push_str(", ");
                }
                type_(o, a);
            }
            o.push('>');
        }
        Type::Tuple(items, _) => {
            o.push('(');
            for (i, a) in items.iter().enumerate() {
                if i > 0 {
                    o.push_str(", ");
                }
                type_(o, a);
            }
            o.push(')');
        }
        Type::Unit(_) => o.push_str("()"),
    }
}

fn block(o: &mut String, b: &Block, depth: usize) {
    o.push_str("{\n");
    for s in &b.stmts {
        indent(o, depth + 1);
        stmt_(o, s, depth + 1);
        o.push('\n');
    }
    if let Some(t) = &b.tail {
        indent(o, depth + 1);
        expr(o, t, depth + 1);
        o.push('\n');
    }
    indent(o, depth);
    o.push('}');
}

fn stmt_(o: &mut String, s: &Stmt, depth: usize) {
    match s {
        Stmt::Let {
            name,
            is_mut,
            ty,
            value,
            ..
        } => {
            o.push_str("let ");
            if *is_mut {
                o.push_str("mut ");
            }
            o.push_str(name);
            if let Some(t) = ty {
                o.push_str(": ");
                type_(o, t);
            }
            o.push_str(" = ");
            expr(o, value, depth);
        }
        Stmt::Return { value, .. } => {
            o.push_str("return");
            if let Some(v) = value {
                o.push(' ');
                expr(o, v, depth);
            }
        }
        Stmt::While { cond, body, .. } => {
            o.push_str("while ");
            expr(o, cond, depth);
            o.push(' ');
            block(o, body, depth);
        }
        Stmt::For {
            var, iter, body, ..
        } => {
            o.push_str("for ");
            o.push_str(var);
            o.push_str(" in ");
            expr(o, iter, depth);
            o.push(' ');
            block(o, body, depth);
        }
        Stmt::Expr(e) => expr(o, e, depth),
    }
}

/// Binding power of a binary op — mirrors the parser's `infix`.
fn bp(op: BinOp) -> u8 {
    match op {
        BinOp::Coalesce => 1,
        BinOp::Or => 2,
        BinOp::And => 3,
        BinOp::Eq | BinOp::Ne => 4,
        BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => 5,
        BinOp::Add | BinOp::Sub => 6,
        BinOp::Mul | BinOp::Div | BinOp::Mod => 7,
    }
}

fn op_str(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Mod => "%",
        BinOp::Eq => "==",
        BinOp::Ne => "!=",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
        BinOp::And => "&&",
        BinOp::Or => "||",
        BinOp::Coalesce => "??",
    }
}

/// An expression that is self-delimiting or atomic doesn't need wrapping when
/// used as a prefix/postfix operand or a call base.
fn is_atom(e: &Expr) -> bool {
    matches!(
        e,
        Expr::Int(..)
            | Expr::Float(..)
            | Expr::Str(..)
            | Expr::Bool(..)
            | Expr::Char(..)
            | Expr::Ident(..)
            | Expr::Call { .. }
            | Expr::Field { .. }
            | Expr::Index { .. }
            | Expr::List { .. }
            | Expr::Map { .. }
            | Expr::Tuple { .. }
            | Expr::StructLit { .. }
    )
}

fn wrapped(o: &mut String, e: &Expr, depth: usize) {
    o.push('(');
    expr(o, e, depth);
    o.push(')');
}

/// A binary operand: wrap when its precedence is looser than the parent, or
/// equal-and-on-the-right (operators are left-associative).
fn bin_operand(o: &mut String, e: &Expr, parent_bp: u8, right: bool, depth: usize) {
    let wrap = match e {
        Expr::Binary { op, .. } => {
            let cbp = bp(*op);
            if right {
                cbp <= parent_bp
            } else {
                cbp < parent_bp
            }
        }
        Expr::Assign { .. } | Expr::Closure { .. } => true,
        _ => false,
    };
    if wrap {
        wrapped(o, e, depth);
    } else {
        expr(o, e, depth);
    }
}

fn expr(o: &mut String, e: &Expr, depth: usize) {
    match e {
        Expr::Int(n, _) => o.push_str(&n.to_string()),
        Expr::Float(x, _) => o.push_str(&format!("{x:?}")), // {:?} always keeps a `.`
        Expr::Str(s, _) => string_lit(o, s),
        Expr::Bool(b, _) => o.push_str(if *b { "true" } else { "false" }),
        Expr::Char(c, _) => {
            o.push('\'');
            char_escaped(o, *c);
            o.push('\'');
        }
        Expr::Ident(n, _) => o.push_str(n),
        Expr::Unary {
            op, expr: inner, ..
        } => {
            o.push_str(match op {
                UnOp::Neg => "-",
                UnOp::Not => "!",
            });
            if is_atom(inner) || matches!(**inner, Expr::Unary { .. }) {
                expr(o, inner, depth);
            } else {
                wrapped(o, inner, depth);
            }
        }
        Expr::Binary { op, lhs, rhs, .. } => {
            let p = bp(*op);
            bin_operand(o, lhs, p, false, depth);
            o.push(' ');
            o.push_str(op_str(*op));
            o.push(' ');
            bin_operand(o, rhs, p, true, depth);
        }
        Expr::Call { callee, args, .. } => {
            base(o, callee, depth);
            o.push('(');
            for (i, a) in args.iter().enumerate() {
                if i > 0 {
                    o.push_str(", ");
                }
                if let Some(n) = &a.name {
                    o.push_str(n);
                    o.push_str(": ");
                }
                expr(o, &a.value, depth);
            }
            o.push(')');
        }
        Expr::Field { base: b, name, .. } => {
            base(o, b, depth);
            o.push('.');
            o.push_str(name);
        }
        Expr::Index { base: b, index, .. } => {
            base(o, b, depth);
            o.push('[');
            expr(o, index, depth);
            o.push(']');
        }
        Expr::Assign { target, value, .. } => {
            expr(o, target, depth);
            o.push_str(" = ");
            expr(o, value, depth);
        }
        Expr::Closure {
            params: ps, body, ..
        } => {
            o.push('|');
            params(o, ps, depth);
            o.push_str("| ");
            expr(o, body, depth);
        }
        Expr::If {
            cond, then, els, ..
        } => {
            o.push_str("if ");
            expr(o, cond, depth);
            o.push(' ');
            block(o, then, depth);
            if let Some(e) = els {
                o.push_str(" else ");
                match &**e {
                    Expr::If { .. } => expr(o, e, depth),
                    Expr::Block(b) => block(o, b, depth),
                    other => {
                        // an else arm that is a bare expression: wrap in a block
                        o.push_str("{\n");
                        indent(o, depth + 1);
                        expr(o, other, depth + 1);
                        o.push('\n');
                        indent(o, depth);
                        o.push('}');
                    }
                }
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            o.push_str("match ");
            expr(o, scrutinee, depth);
            o.push_str(" {\n");
            for arm in arms {
                indent(o, depth + 1);
                pattern(o, &arm.pat);
                if let Some(g) = &arm.guard {
                    o.push_str(" if ");
                    expr(o, g, depth + 1);
                }
                o.push_str(" => ");
                expr(o, &arm.body, depth + 1);
                o.push_str(",\n");
            }
            indent(o, depth);
            o.push('}');
        }
        Expr::Block(b) => block(o, b, depth),
        Expr::List { items, .. } => {
            o.push('[');
            for (i, it) in items.iter().enumerate() {
                if i > 0 {
                    o.push_str(", ");
                }
                expr(o, it, depth);
            }
            o.push(']');
        }
        Expr::Map { entries, .. } => {
            o.push('{');
            for (i, (k, v)) in entries.iter().enumerate() {
                if i > 0 {
                    o.push_str(", ");
                }
                expr(o, k, depth);
                o.push_str(": ");
                expr(o, v, depth);
            }
            o.push('}');
        }
        Expr::Tuple { items, .. } => {
            o.push('(');
            for (i, it) in items.iter().enumerate() {
                if i > 0 {
                    o.push_str(", ");
                }
                expr(o, it, depth);
            }
            if items.len() == 1 {
                o.push(','); // one-tuple: (x,)
            }
            o.push(')');
        }
        Expr::StructLit { name, fields, .. } => {
            o.push_str(name);
            o.push_str(" { ");
            for (i, (fname, val)) in fields.iter().enumerate() {
                if i > 0 {
                    o.push_str(", ");
                }
                o.push_str(fname);
                o.push_str(": ");
                expr(o, val, depth);
            }
            o.push_str(" }");
        }
        Expr::Try { expr: inner, .. } => {
            if is_atom(inner) {
                expr(o, inner, depth);
            } else {
                wrapped(o, inner, depth);
            }
            o.push('?');
        }
    }
}

/// A call/field/index base: wrap unless it's already atomic.
fn base(o: &mut String, e: &Expr, depth: usize) {
    if is_atom(e) {
        expr(o, e, depth);
    } else {
        wrapped(o, e, depth);
    }
}

fn pattern(o: &mut String, p: &Pattern) {
    match p {
        Pattern::Wildcard(_) => o.push('_'),
        Pattern::Bind(n, _) => o.push_str(n),
        Pattern::Int(n, _) => o.push_str(&n.to_string()),
        Pattern::Str(s, _) => string_lit(o, s),
        Pattern::Bool(b, _) => o.push_str(if *b { "true" } else { "false" }),
        Pattern::Variant { name, bindings, .. } => {
            o.push_str(name);
            if !bindings.is_empty() {
                o.push('(');
                for (i, b) in bindings.iter().enumerate() {
                    if i > 0 {
                        o.push_str(", ");
                    }
                    pattern(o, b);
                }
                o.push(')');
            }
        }
    }
}

fn string_lit(o: &mut String, s: &str) {
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\t' => o.push_str("\\t"),
            '\r' => o.push_str("\\r"),
            _ => o.push(c),
        }
    }
    o.push('"');
}

fn char_escaped(o: &mut String, c: char) {
    match c {
        '\'' => o.push_str("\\'"),
        '\\' => o.push_str("\\\\"),
        '\n' => o.push_str("\\n"),
        '\t' => o.push_str("\\t"),
        '\r' => o.push_str("\\r"),
        _ => o.push(c),
    }
}
