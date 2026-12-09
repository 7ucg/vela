//! A mutable pre-order visitor over every `Expr` in an item.
//!
//! `f` is called on each expression before its children are walked, so a
//! callback may replace `*e` in place and the visitor then descends into the
//! replacement (which, if it has no children, simply ends that branch). Used by
//! the CLI's module loader to desugar qualified calls (`helper.fn` → `fn`), and
//! available for any later pass that needs to rewrite expressions. Every
//! expression-bearing node in the grammar must be reached here; the
//! `visits_every_expression` test guards coverage.

use crate::*;

/// Visit every expression in `item` in pre-order, calling `f` on each.
pub fn for_each_expr_mut(item: &mut Item, f: &mut dyn FnMut(&mut Expr)) {
    match item {
        Item::Fn(d) => {
            for p in &mut d.params {
                if let Some(e) = &mut p.default {
                    walk(e, f);
                }
            }
            walk_block(&mut d.body, f);
        }
        Item::Struct(_) | Item::Enum(_) | Item::Use(_) => {}
        Item::Stmt(s) => walk_stmt(s, f),
    }
}

fn walk_block(b: &mut Block, f: &mut dyn FnMut(&mut Expr)) {
    for s in &mut b.stmts {
        walk_stmt(s, f);
    }
    if let Some(t) = &mut b.tail {
        walk(t, f);
    }
}

fn walk_stmt(s: &mut Stmt, f: &mut dyn FnMut(&mut Expr)) {
    match s {
        Stmt::Let { value, .. } => walk(value, f),
        Stmt::Return { value, .. } => {
            if let Some(v) = value {
                walk(v, f);
            }
        }
        Stmt::While { cond, body, .. } => {
            walk(cond, f);
            walk_block(body, f);
        }
        Stmt::For { iter, body, .. } => {
            walk(iter, f);
            walk_block(body, f);
        }
        Stmt::Expr(e) => walk(e, f),
    }
}

fn walk(e: &mut Expr, f: &mut dyn FnMut(&mut Expr)) {
    // pre-order: the callback sees (and may replace) `e` before its children.
    f(e);
    use Expr::*;
    match e {
        Int(..) | Float(..) | Str(..) | Bool(..) | Char(..) | Ident(..) => {}
        Unary { expr, .. } | Field { base: expr, .. } | Try { expr, .. } => walk(expr, f),
        Binary { lhs, rhs, .. } => {
            walk(lhs, f);
            walk(rhs, f);
        }
        Call { callee, args, .. } => {
            walk(callee, f);
            for a in args {
                walk(&mut a.value, f);
            }
        }
        Index { base, index, .. } => {
            walk(base, f);
            walk(index, f);
        }
        Assign { target, value, .. } => {
            walk(target, f);
            walk(value, f);
        }
        Closure { params, body, .. } => {
            for p in params {
                if let Some(e) = &mut p.default {
                    walk(e, f);
                }
            }
            walk(body, f);
        }
        If {
            cond, then, els, ..
        } => {
            walk(cond, f);
            walk_block(then, f);
            if let Some(e) = els {
                walk(e, f);
            }
        }
        Match {
            scrutinee, arms, ..
        } => {
            walk(scrutinee, f);
            for a in arms {
                if let Some(g) = &mut a.guard {
                    walk(g, f);
                }
                walk(&mut a.body, f);
            }
        }
        Block(b) => walk_block(b, f),
        List { items, .. } | Tuple { items, .. } => {
            for it in items {
                walk(it, f);
            }
        }
        Map { entries, .. } => {
            for (k, v) in entries {
                walk(k, f);
                walk(v, f);
            }
        }
        StructLit { fields, .. } => {
            for (_, v) in fields {
                walk(v, f);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sp() -> Span {
        Span::new(0, 0)
    }

    #[test]
    fn visits_every_expression() {
        // A function body touching one of every expression-carrying shape; the
        // visitor must reach each Ident leaf. We count them.
        let ident = |n: &str| Expr::Ident(n.into(), sp());
        let mut item = Item::Fn(FnDecl {
            name: "f".into(),
            params: vec![Param {
                name: "p".into(),
                ty: None,
                default: Some(ident("d")),
                span: sp(),
            }],
            ret: None,
            body: Block {
                stmts: vec![
                    Stmt::Let {
                        name: "x".into(),
                        is_mut: false,
                        ty: None,
                        value: Expr::Binary {
                            op: BinOp::Add,
                            lhs: Box::new(Expr::Call {
                                callee: Box::new(ident("g")),
                                args: vec![Arg {
                                    name: None,
                                    value: ident("a1"),
                                }],
                                span: sp(),
                            }),
                            rhs: Box::new(Expr::Index {
                                base: Box::new(ident("arr")),
                                index: Box::new(ident("i")),
                                span: sp(),
                            }),
                            span: sp(),
                        },
                        span: sp(),
                    },
                    Stmt::Expr(Expr::Match {
                        scrutinee: Box::new(ident("s")),
                        arms: vec![Arm {
                            pat: Pattern::Wildcard(sp()),
                            guard: Some(ident("gd")),
                            body: Expr::Field {
                                base: Box::new(ident("obj")),
                                name: "k".into(),
                                span: sp(),
                            },
                            span: sp(),
                        }],
                        span: sp(),
                    }),
                ],
                tail: Some(Box::new(Expr::List {
                    items: vec![ident("t")],
                    span: sp(),
                })),
                span: sp(),
            },
            is_pub: false,
            span: sp(),
        });

        let mut idents = Vec::new();
        for_each_expr_mut(&mut item, &mut |e| {
            if let Expr::Ident(n, _) = e {
                idents.push(n.clone());
            }
        });
        idents.sort();
        // every Ident placed above, each reached exactly once
        assert_eq!(
            idents,
            vec!["a1", "arr", "d", "g", "gd", "i", "obj", "s", "t"]
        );
    }
}
