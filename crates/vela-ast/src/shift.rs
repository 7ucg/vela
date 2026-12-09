//! Shift every source span in a subtree by a fixed byte delta.
//!
//! Multi-file programs parse each module independently, so every module's spans
//! are byte offsets into *its own* source (all starting near 0). To merge the
//! modules into one program and still map a diagnostic back to the file it came
//! from, the CLI loader lays the module sources end to end and shifts each
//! module's spans by that module's base offset in the combined buffer. A span is
//! then a global offset the loader can attribute to exactly one module.
//!
//! Every `Span` in the grammar must be covered here; a missed variant would keep
//! a local (near-zero) offset and mis-attribute that one error to the first
//! module. The `shifts_every_span` test guards against that.

use crate::*;

impl Item {
    /// Add `delta` to every span in this item (and its subtree).
    pub fn offset_spans(&mut self, delta: u32) {
        match self {
            Item::Fn(d) => d.offset_spans(delta),
            Item::Struct(d) => {
                d.span.shift(delta);
                for f in &mut d.fields {
                    f.span.shift(delta);
                    shift_type(&mut f.ty, delta);
                }
            }
            Item::Enum(d) => {
                d.span.shift(delta);
                for v in &mut d.variants {
                    v.span.shift(delta);
                    for t in &mut v.payload {
                        shift_type(t, delta);
                    }
                }
            }
            Item::Use(u) => u.span.shift(delta),
            Item::Stmt(s) => shift_stmt(s, delta),
        }
    }
}

impl FnDecl {
    fn offset_spans(&mut self, delta: u32) {
        self.span.shift(delta);
        for p in &mut self.params {
            shift_param(p, delta);
        }
        if let Some(t) = &mut self.ret {
            shift_type(t, delta);
        }
        shift_block(&mut self.body, delta);
    }
}

impl Span {
    fn shift(&mut self, delta: u32) {
        self.start = self.start.saturating_add(delta);
        self.end = self.end.saturating_add(delta);
    }
}

fn shift_param(p: &mut Param, d: u32) {
    p.span.shift(d);
    if let Some(t) = &mut p.ty {
        shift_type(t, d);
    }
    if let Some(e) = &mut p.default {
        shift_expr(e, d);
    }
}

fn shift_type(t: &mut Type, d: u32) {
    match t {
        Type::Name(_, s) | Type::Unit(s) => s.shift(d),
        Type::App(_, args, s) => {
            s.shift(d);
            for a in args {
                shift_type(a, d);
            }
        }
        Type::Tuple(items, s) => {
            s.shift(d);
            for it in items {
                shift_type(it, d);
            }
        }
    }
}

fn shift_block(b: &mut Block, d: u32) {
    b.span.shift(d);
    for s in &mut b.stmts {
        shift_stmt(s, d);
    }
    if let Some(t) = &mut b.tail {
        shift_expr(t, d);
    }
}

fn shift_stmt(s: &mut Stmt, d: u32) {
    match s {
        Stmt::Let {
            ty, value, span, ..
        } => {
            span.shift(d);
            if let Some(t) = ty {
                shift_type(t, d);
            }
            shift_expr(value, d);
        }
        Stmt::Return { value, span } => {
            span.shift(d);
            if let Some(v) = value {
                shift_expr(v, d);
            }
        }
        Stmt::While { cond, body, span } => {
            span.shift(d);
            shift_expr(cond, d);
            shift_block(body, d);
        }
        Stmt::For {
            iter, body, span, ..
        } => {
            span.shift(d);
            shift_expr(iter, d);
            shift_block(body, d);
        }
        Stmt::Expr(e) => shift_expr(e, d),
    }
}

fn shift_pattern(p: &mut Pattern, d: u32) {
    match p {
        Pattern::Wildcard(s)
        | Pattern::Bind(_, s)
        | Pattern::Int(_, s)
        | Pattern::Str(_, s)
        | Pattern::Bool(_, s) => s.shift(d),
        Pattern::Variant { bindings, span, .. } => {
            span.shift(d);
            for b in bindings {
                shift_pattern(b, d);
            }
        }
    }
}

fn shift_expr(e: &mut Expr, d: u32) {
    use Expr::*;
    match e {
        Int(_, s) | Float(_, s) | Str(_, s) | Bool(_, s) | Char(_, s) | Ident(_, s) => s.shift(d),
        Unary { expr, span, .. } => {
            span.shift(d);
            shift_expr(expr, d);
        }
        Binary { lhs, rhs, span, .. } => {
            span.shift(d);
            shift_expr(lhs, d);
            shift_expr(rhs, d);
        }
        Call { callee, args, span } => {
            span.shift(d);
            shift_expr(callee, d);
            for a in args {
                shift_expr(&mut a.value, d);
            }
        }
        Field { base, span, .. } => {
            span.shift(d);
            shift_expr(base, d);
        }
        Index { base, index, span } => {
            span.shift(d);
            shift_expr(base, d);
            shift_expr(index, d);
        }
        Assign {
            target,
            value,
            span,
        } => {
            span.shift(d);
            shift_expr(target, d);
            shift_expr(value, d);
        }
        Closure { params, body, span } => {
            span.shift(d);
            for p in params {
                shift_param(p, d);
            }
            shift_expr(body, d);
        }
        If {
            cond,
            then,
            els,
            span,
        } => {
            span.shift(d);
            shift_expr(cond, d);
            shift_block(then, d);
            if let Some(e) = els {
                shift_expr(e, d);
            }
        }
        Match {
            scrutinee,
            arms,
            span,
        } => {
            span.shift(d);
            shift_expr(scrutinee, d);
            for a in arms {
                a.span.shift(d);
                shift_pattern(&mut a.pat, d);
                if let Some(g) = &mut a.guard {
                    shift_expr(g, d);
                }
                shift_expr(&mut a.body, d);
            }
        }
        Block(b) => shift_block(b, d),
        List { items, span } | Tuple { items, span } => {
            span.shift(d);
            for it in items {
                shift_expr(it, d);
            }
        }
        Map { entries, span } => {
            span.shift(d);
            for (k, v) in entries {
                shift_expr(k, d);
                shift_expr(v, d);
            }
        }
        StructLit { fields, span, .. } => {
            span.shift(d);
            for (_, v) in fields {
                shift_expr(v, d);
            }
        }
        Try { expr, span } => {
            span.shift(d);
            shift_expr(expr, d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sp(a: u32, b: u32) -> Span {
        Span::new(a, b)
    }

    #[test]
    fn shifts_every_span_in_a_nested_item() {
        // A function whose body nests a Let → Binary → Call → Arg → Int, plus a
        // typed param with a default and a return type and a tail expression:
        // one of every span-bearing shape the shifter must reach.
        let mut item = Item::Fn(FnDecl {
            name: "f".into(),
            params: vec![Param {
                name: "a".into(),
                ty: Some(Type::Name("Int".into(), sp(4, 7))),
                default: Some(Expr::Int(0, sp(10, 11))),
                span: sp(2, 11),
            }],
            ret: Some(Type::Name("Int".into(), sp(15, 18))),
            body: Block {
                stmts: vec![Stmt::Let {
                    name: "x".into(),
                    is_mut: false,
                    ty: None,
                    value: Expr::Binary {
                        op: BinOp::Add,
                        lhs: Box::new(Expr::Int(1, sp(30, 31))),
                        rhs: Box::new(Expr::Call {
                            callee: Box::new(Expr::Ident("g".into(), sp(34, 35))),
                            args: vec![Arg {
                                name: None,
                                value: Expr::Int(2, sp(36, 37)),
                            }],
                            span: sp(34, 38),
                        }),
                        span: sp(30, 38),
                    },
                    span: sp(24, 38),
                }],
                tail: Some(Box::new(Expr::Ident("x".into(), sp(42, 43)))),
                span: sp(20, 45),
            },
            is_pub: false,
            span: sp(0, 46),
        });

        let d = 1000;
        item.offset_spans(d);

        // Every span above, shifted by exactly `d`. If the shifter missed a
        // variant its span would still read its original (near-zero) value.
        let Item::Fn(f) = &item else { unreachable!() };
        assert_eq!(f.span, sp(1000, 1046));
        assert_eq!(f.params[0].span, sp(1002, 1011));
        let Some(Type::Name(_, s)) = &f.params[0].ty else {
            unreachable!()
        };
        assert_eq!(*s, sp(1004, 1007));
        assert_eq!(f.params[0].default.as_ref().unwrap().span(), sp(1010, 1011));
        let Some(Type::Name(_, rs)) = &f.ret else {
            unreachable!()
        };
        assert_eq!(*rs, sp(1015, 1018));
        assert_eq!(f.body.span, sp(1020, 1045));
        assert_eq!(f.body.tail.as_ref().unwrap().span(), sp(1042, 1043));
        let Stmt::Let { span, value, .. } = &f.body.stmts[0] else {
            unreachable!()
        };
        assert_eq!(*span, sp(1024, 1038));
        // deep inside the Binary → Call → Arg
        let Expr::Binary { rhs, span, .. } = value else {
            unreachable!()
        };
        assert_eq!(*span, sp(1030, 1038));
        let Expr::Call { callee, args, span } = rhs.as_ref() else {
            unreachable!()
        };
        assert_eq!(*span, sp(1034, 1038));
        assert_eq!(callee.span(), sp(1034, 1035));
        assert_eq!(args[0].value.span(), sp(1036, 1037));
    }
}
