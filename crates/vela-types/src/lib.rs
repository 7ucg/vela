//! Vela static checks — the beginnings of the type pass (ADR 0004: no user
//! generics/traits in v0.1). M1 ships one sound, conservative check the bytecode
//! compiler doesn't do: **arity of calls to user-defined functions**.
//!
//! It is deliberately conservative — it only reports an error it is certain
//! about, so it never rejects a valid program:
//!   * only *positional* calls (no named args) are checked;
//!   * only calls whose callee is a bare name of a top-level `fn`;
//!   * if that name is *also* bound anywhere as a variable/parameter/closure
//!     param/pattern (so the call might hit a different callable), the check is
//!     skipped rather than risk a false positive.
//!
//! Default parameters set the minimum; the declared count is the maximum.
//!
//! Real type inference (structs/enums, operator/field types) is the next pass.

use std::collections::{HashMap, HashSet};
use vela_ast::{BinOp, Block, Expr, Item, Pattern, Program, Span, Stmt};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeError {
    pub span: Span,
    pub msg: String,
}

/// Run the static checks over a (already name-resolved) program.
pub fn check(program: &Program) -> Result<(), Vec<TypeError>> {
    let mut errs = Vec::new();
    // name -> (min positional args, max positional args)
    let mut fns: Fns = HashMap::new();
    for item in &program.items {
        if let Item::Fn(f) = item {
            let max = f.params.len();
            let min = f.params.iter().filter(|p| p.default.is_none()).count();
            let ps: Vec<String> = f
                .params
                .iter()
                .map(|p| {
                    if p.default.is_some() {
                        format!("{} = …", p.name)
                    } else {
                        p.name.clone()
                    }
                })
                .collect();
            let sig = format!("{}({})", f.name, ps.join(", "));
            // Two top-level `fn`s with the same name silently shadow each other
            // in the compiler's resolver (last wins) — always a bug, never
            // intended. Flag the redefinition. Sound: no valid program defines
            // one function twice.
            if let Some((.., prev)) = fns.insert(f.name.clone(), (min, max, sig, f.span)) {
                errs.push(TypeError {
                    // point at the `fn name(...)` header, not the whole body
                    span: Span::new(f.span.start, f.body.span.start),
                    msg: format!(
                        "duplicate definition of function `{}`; already defined at byte {}",
                        f.name, prev.start
                    ),
                });
            }
        }
    }

    // Structural duplicate-declaration checks — all sound: a valid program
    // never declares the same name twice in one place. A duplicate type name,
    // repeated enum variant, or repeated parameter is always a bug (the later
    // one silently wins or makes a binding ambiguous).
    let mut type_names: HashMap<String, Span> = HashMap::new();
    for item in &program.items {
        match item {
            Item::Fn(f) => {
                let mut seen = HashSet::new();
                for p in &f.params {
                    if !seen.insert(p.name.as_str()) {
                        errs.push(TypeError {
                            span: p.span,
                            msg: format!("duplicate parameter `{}` in `{}`", p.name, f.name),
                        });
                    }
                }
            }
            Item::Struct(s) => {
                if let Some(prev) = type_names.insert(s.name.clone(), s.span) {
                    errs.push(TypeError {
                        // point at the `struct Name` header, not every field
                        span: Span::new(
                            s.span.start,
                            s.fields.first().map_or(s.span.end, |f| f.span.start),
                        ),
                        msg: format!(
                            "duplicate type definition `{}` (already defined at byte {})",
                            s.name, prev.start
                        ),
                    });
                }
            }
            Item::Enum(e) => {
                if let Some(prev) = type_names.insert(e.name.clone(), e.span) {
                    errs.push(TypeError {
                        // point at the `enum Name` header, not every variant
                        span: Span::new(
                            e.span.start,
                            e.variants.first().map_or(e.span.end, |v| v.span.start),
                        ),
                        msg: format!(
                            "duplicate type definition `{}` (already defined at byte {})",
                            e.name, prev.start
                        ),
                    });
                }
                let mut vseen = HashSet::new();
                for v in &e.variants {
                    if !vseen.insert(v.name.as_str()) {
                        errs.push(TypeError {
                            span: v.span,
                            msg: format!("duplicate variant `{}` in enum `{}`", v.name, e.name),
                        });
                    }
                }
            }
            _ => {}
        }
    }

    // Every name bound as a value anywhere. A call to such a name is skipped:
    // the binding may shadow the function with another callable.
    let mut bound: HashSet<String> = HashSet::new();
    for item in &program.items {
        match item {
            Item::Fn(f) => {
                for p in &f.params {
                    bound.insert(p.name.clone());
                }
                collect_block(&f.body, &mut bound);
            }
            Item::Stmt(s) => collect_stmt(s, &mut bound),
            _ => {}
        }
    }

    for item in &program.items {
        match item {
            Item::Fn(f) => check_block(&f.body, &fns, &bound, &mut errs),
            Item::Stmt(s) => check_stmt(s, &fns, &bound, &mut errs),
            _ => {}
        }
    }

    // Local type inference: flag expressions that would *definitely* fail at
    // runtime on a type mismatch (sound — see the `types` module). Any value of
    // unknown type (a param, a call result, a reassigned var) is `Ty::Unknown`
    // and never flagged, so this never rejects a valid program.
    let reassigned = types::reassigned_idents(program);
    let mut top_env: types::TyEnv = HashMap::new();
    for item in &program.items {
        match item {
            Item::Fn(f) => {
                let mut env: types::TyEnv = HashMap::new();
                types::type_block(&f.body, &mut env, &reassigned, &mut errs);
            }
            Item::Stmt(s) => types::type_stmt(s, &mut top_env, &reassigned, &mut errs),
            _ => {}
        }
    }

    errs.sort_by_key(|e| e.span.start);
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs)
    }
}

// ---- pass 1: collect every bound name ----

fn collect_block(b: &Block, out: &mut HashSet<String>) {
    for s in &b.stmts {
        collect_stmt(s, out);
    }
    if let Some(t) = &b.tail {
        collect_expr(t, out);
    }
}

fn collect_stmt(s: &Stmt, out: &mut HashSet<String>) {
    match s {
        Stmt::Let { name, value, .. } => {
            out.insert(name.clone());
            collect_expr(value, out);
        }
        Stmt::Return { value, .. } => {
            if let Some(v) = value {
                collect_expr(v, out);
            }
        }
        Stmt::While { cond, body, .. } => {
            collect_expr(cond, out);
            collect_block(body, out);
        }
        Stmt::For {
            var, iter, body, ..
        } => {
            out.insert(var.clone());
            collect_expr(iter, out);
            collect_block(body, out);
        }
        Stmt::Expr(e) => collect_expr(e, out),
    }
}

fn collect_pattern(p: &Pattern, out: &mut HashSet<String>) {
    match p {
        Pattern::Bind(name, _) => {
            out.insert(name.clone());
        }
        Pattern::Variant { bindings, .. } => {
            for b in bindings {
                collect_pattern(b, out);
            }
        }
        _ => {}
    }
}

fn collect_expr(e: &Expr, out: &mut HashSet<String>) {
    match e {
        Expr::Unary { expr, .. } | Expr::Try { expr, .. } => collect_expr(expr, out),
        Expr::Binary { lhs, rhs, .. } => {
            collect_expr(lhs, out);
            collect_expr(rhs, out);
        }
        Expr::Call { callee, args, .. } => {
            collect_expr(callee, out);
            for a in args {
                collect_expr(&a.value, out);
            }
        }
        Expr::Field { base, .. } => collect_expr(base, out),
        Expr::Index { base, index, .. } => {
            collect_expr(base, out);
            collect_expr(index, out);
        }
        Expr::Assign { target, value, .. } => {
            collect_expr(target, out);
            collect_expr(value, out);
        }
        Expr::Closure { params, body, .. } => {
            for p in params {
                out.insert(p.name.clone());
            }
            collect_expr(body, out);
        }
        Expr::If {
            cond, then, els, ..
        } => {
            collect_expr(cond, out);
            collect_block(then, out);
            if let Some(e) = els {
                collect_expr(e, out);
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            collect_expr(scrutinee, out);
            for arm in arms {
                collect_pattern(&arm.pat, out);
                if let Some(g) = &arm.guard {
                    collect_expr(g, out);
                }
                collect_expr(&arm.body, out);
            }
        }
        Expr::Block(b) => collect_block(b, out),
        Expr::List { items, .. } | Expr::Tuple { items, .. } => {
            for i in items {
                collect_expr(i, out);
            }
        }
        Expr::Map { entries, .. } => {
            for (k, v) in entries {
                collect_expr(k, out);
                collect_expr(v, out);
            }
        }
        Expr::StructLit { fields, .. } => {
            for (_, v) in fields {
                collect_expr(v, out);
            }
        }
        // leaves
        Expr::Int(..)
        | Expr::Float(..)
        | Expr::Str(..)
        | Expr::Bool(..)
        | Expr::Char(..)
        | Expr::Ident(..) => {}
    }
}

// ---- pass 2: check call arities ----

// name -> (min positional args, max positional args, rendered signature, def span)
type Fns = HashMap<String, (usize, usize, String, Span)>;

fn check_block(b: &Block, fns: &Fns, bound: &HashSet<String>, errs: &mut Vec<TypeError>) {
    for s in &b.stmts {
        check_stmt(s, fns, bound, errs);
    }
    if let Some(t) = &b.tail {
        check_expr(t, fns, bound, errs);
    }
}

fn check_stmt(s: &Stmt, fns: &Fns, bound: &HashSet<String>, errs: &mut Vec<TypeError>) {
    match s {
        Stmt::Let { value, .. } => check_expr(value, fns, bound, errs),
        Stmt::Return { value, .. } => {
            if let Some(v) = value {
                check_expr(v, fns, bound, errs);
            }
        }
        Stmt::While { cond, body, .. } => {
            check_expr(cond, fns, bound, errs);
            check_block(body, fns, bound, errs);
        }
        Stmt::For { iter, body, .. } => {
            check_expr(iter, fns, bound, errs);
            check_block(body, fns, bound, errs);
        }
        Stmt::Expr(e) => check_expr(e, fns, bound, errs),
    }
}

fn check_expr(e: &Expr, fns: &Fns, bound: &HashSet<String>, errs: &mut Vec<TypeError>) {
    if let Expr::Call { callee, args, span } = e {
        // recurse first so nested calls are also checked
        check_expr(callee, fns, bound, errs);
        for a in args {
            check_expr(&a.value, fns, bound, errs);
        }
        if let Expr::Ident(name, _) = callee.as_ref() {
            let positional = args.iter().all(|a| a.name.is_none());
            if positional && !bound.contains(name) {
                if let Some((min, max, sig, _)) = fns.get(name) {
                    let n = args.len();
                    if n < *min || n > *max {
                        let want = if min == max {
                            format!("{min}")
                        } else {
                            format!("{min}–{max}")
                        };
                        errs.push(TypeError {
                            span: *span,
                            msg: format!(
                                "`{name}` takes {want} argument(s), but {n} were given\n\
                                 help: `{name}` is defined as `{sig}`"
                            ),
                        });
                    }
                }
            }
        }
        return;
    }
    // non-call: recurse into children
    match e {
        Expr::Unary { expr, .. } | Expr::Try { expr, .. } => check_expr(expr, fns, bound, errs),
        Expr::Binary { lhs, rhs, .. } => {
            check_expr(lhs, fns, bound, errs);
            check_expr(rhs, fns, bound, errs);
        }
        Expr::Field { base, .. } => check_expr(base, fns, bound, errs),
        Expr::Index { base, index, .. } => {
            check_expr(base, fns, bound, errs);
            check_expr(index, fns, bound, errs);
        }
        Expr::Assign { target, value, .. } => {
            check_expr(target, fns, bound, errs);
            check_expr(value, fns, bound, errs);
        }
        Expr::Closure { body, .. } => check_expr(body, fns, bound, errs),
        Expr::If {
            cond, then, els, ..
        } => {
            check_expr(cond, fns, bound, errs);
            check_block(then, fns, bound, errs);
            if let Some(e) = els {
                check_expr(e, fns, bound, errs);
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            check_expr(scrutinee, fns, bound, errs);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    check_expr(g, fns, bound, errs);
                }
                check_expr(&arm.body, fns, bound, errs);
            }
        }
        Expr::Block(b) => check_block(b, fns, bound, errs),
        Expr::List { items, .. } | Expr::Tuple { items, .. } => {
            for i in items {
                check_expr(i, fns, bound, errs);
            }
        }
        Expr::Map { entries, .. } => {
            for (k, v) in entries {
                check_expr(k, fns, bound, errs);
                check_expr(v, fns, bound, errs);
            }
        }
        Expr::StructLit { fields, .. } => {
            for (_, v) in fields {
                check_expr(v, fns, bound, errs);
            }
        }
        _ => {}
    }
}

// ---- local type inference: definite-type-error checks ----
//
// A conservative, *sound* type pass: it assigns each expression a `Ty` bottom-up
// and reports only the mismatches that the VM would turn into a runtime error.
// The rules mirror `velavm`'s `arith`/`Neg`/`Not`/`JumpIfFalse` exactly, so a
// flagged program is one that *cannot* run. Anything whose type isn't statically
// known — a parameter, a call result, a field/index, a reassigned variable — is
// `Ty::Unknown`, and a check fires only when every operand's type is known, so
// this never rejects a valid program (ADR 0008). Real struct/enum/return-type
// inference is still future work; this is the literal/operator-level slice.
pub mod types {
    use super::TypeError;
    use std::collections::{HashMap, HashSet};
    use vela_ast::{BinOp, Block, Expr, Program, Stmt, UnOp};

    /// The small type lattice. `Unknown` is the top — it absorbs anything we
    /// can't pin down and suppresses every check that touches it.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Ty {
        Int,
        Float,
        Str,
        Bool,
        List,
        Map,
        Unknown,
    }

    /// name -> statically known type of the binding in the current scope.
    pub type TyEnv = HashMap<String, Ty>;

    fn name(t: Ty) -> &'static str {
        match t {
            Ty::Int => "Int",
            Ty::Float => "Float",
            Ty::Str => "Str",
            Ty::Bool => "Bool",
            Ty::List => "List",
            Ty::Map => "Map",
            Ty::Unknown => "?",
        }
    }

    /// Every identifier reassigned (`x = …`) anywhere in the program. Such a
    /// variable can hold more than one type over its life, so we treat it as
    /// `Unknown` — reassignment downgrades precision, never soundness. Index and
    /// field stores (`xs[i] = v`, `p.x = v`) don't rebind the name, so they
    /// don't count.
    pub fn reassigned_idents(program: &Program) -> HashSet<String> {
        let mut out = HashSet::new();
        for item in &program.items {
            match item {
                vela_ast::Item::Fn(f) => reassigned_block(&f.body, &mut out),
                vela_ast::Item::Stmt(s) => reassigned_stmt(s, &mut out),
                _ => {}
            }
        }
        out
    }

    fn reassigned_block(b: &Block, out: &mut HashSet<String>) {
        for s in &b.stmts {
            reassigned_stmt(s, out);
        }
        if let Some(t) = &b.tail {
            reassigned_expr(t, out);
        }
    }

    fn reassigned_stmt(s: &Stmt, out: &mut HashSet<String>) {
        match s {
            Stmt::Let { value, .. } => reassigned_expr(value, out),
            Stmt::Return { value, .. } => {
                if let Some(v) = value {
                    reassigned_expr(v, out);
                }
            }
            Stmt::While { cond, body, .. } => {
                reassigned_expr(cond, out);
                reassigned_block(body, out);
            }
            Stmt::For { iter, body, .. } => {
                reassigned_expr(iter, out);
                reassigned_block(body, out);
            }
            Stmt::Expr(e) => reassigned_expr(e, out),
        }
    }

    fn reassigned_expr(e: &Expr, out: &mut HashSet<String>) {
        match e {
            Expr::Assign { target, value, .. } => {
                if let Expr::Ident(n, _) = target.as_ref() {
                    out.insert(n.clone());
                }
                reassigned_expr(target, out);
                reassigned_expr(value, out);
            }
            Expr::Unary { expr, .. } | Expr::Try { expr, .. } => reassigned_expr(expr, out),
            Expr::Binary { lhs, rhs, .. } => {
                reassigned_expr(lhs, out);
                reassigned_expr(rhs, out);
            }
            Expr::Call { callee, args, .. } => {
                reassigned_expr(callee, out);
                for a in args {
                    reassigned_expr(&a.value, out);
                }
            }
            Expr::Field { base, .. } => reassigned_expr(base, out),
            Expr::Index { base, index, .. } => {
                reassigned_expr(base, out);
                reassigned_expr(index, out);
            }
            Expr::Closure { body, .. } => reassigned_expr(body, out),
            Expr::If {
                cond, then, els, ..
            } => {
                reassigned_expr(cond, out);
                reassigned_block(then, out);
                if let Some(e) = els {
                    reassigned_expr(e, out);
                }
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                reassigned_expr(scrutinee, out);
                for a in arms {
                    reassigned_expr(&a.body, out);
                    if let Some(g) = &a.guard {
                        reassigned_expr(g, out);
                    }
                }
            }
            Expr::Block(b) => reassigned_block(b, out),
            Expr::List { items, .. } | Expr::Tuple { items, .. } => {
                for i in items {
                    reassigned_expr(i, out);
                }
            }
            Expr::Map { entries, .. } => {
                for (k, v) in entries {
                    reassigned_expr(k, out);
                    reassigned_expr(v, out);
                }
            }
            Expr::StructLit { fields, .. } => {
                for (_, v) in fields {
                    reassigned_expr(v, out);
                }
            }
            _ => {}
        }
    }

    /// Is `a <op> b` a valid arithmetic pairing? Mirrors `velavm::arith` exactly:
    /// `+` also concatenates two strings; `%` is Int-only; mixed Int/Float is an
    /// error. Only consulted when both types are known.
    fn arith_ok(op: BinOp, a: Ty, b: Ty) -> bool {
        use Ty::*;
        match op {
            BinOp::Add => matches!((a, b), (Int, Int) | (Float, Float) | (Str, Str)),
            BinOp::Sub | BinOp::Mul | BinOp::Div => {
                matches!((a, b), (Int, Int) | (Float, Float))
            }
            BinOp::Mod => matches!((a, b), (Int, Int)),
            _ => true,
        }
    }

    fn op_sym(op: BinOp) -> &'static str {
        match op {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Mod => "%",
            _ => "?",
        }
    }

    /// Type-check a block in its own scope (bindings don't leak to the parent),
    /// returning the type of its tail expression.
    pub fn type_block(
        b: &Block,
        parent: &TyEnv,
        reassigned: &HashSet<String>,
        errs: &mut Vec<TypeError>,
    ) -> Ty {
        let mut env = parent.clone();
        for s in &b.stmts {
            type_stmt(s, &mut env, reassigned, errs);
        }
        match &b.tail {
            Some(t) => type_expr(t, &env, reassigned, errs),
            None => Ty::Unknown,
        }
    }

    pub fn type_stmt(
        s: &Stmt,
        env: &mut TyEnv,
        reassigned: &HashSet<String>,
        errs: &mut Vec<TypeError>,
    ) {
        match s {
            Stmt::Let { name, value, .. } => {
                let ty = type_expr(value, env, reassigned, errs);
                // a variable that's reassigned elsewhere can change type → Unknown
                let ty = if reassigned.contains(name) {
                    Ty::Unknown
                } else {
                    ty
                };
                env.insert(name.clone(), ty);
            }
            Stmt::Return { value, .. } => {
                if let Some(v) = value {
                    type_expr(v, env, reassigned, errs);
                }
            }
            Stmt::While { cond, body, .. } => {
                let ct = type_expr(cond, env, reassigned, errs);
                check_cond(ct, cond, errs);
                type_block(body, env, reassigned, errs);
            }
            Stmt::For {
                var, iter, body, ..
            } => {
                type_expr(iter, env, reassigned, errs);
                // the loop variable's element type is unknown
                let mut benv = env.clone();
                benv.insert(var.clone(), Ty::Unknown);
                type_block(body, &benv, reassigned, errs);
            }
            Stmt::Expr(e) => {
                type_expr(e, env, reassigned, errs);
            }
        }
    }

    fn check_cond(ct: Ty, cond: &Expr, errs: &mut Vec<TypeError>) {
        if ct != Ty::Unknown && ct != Ty::Bool {
            errs.push(TypeError {
                span: cond.span(),
                msg: format!("condition must be a Bool, got {}", name(ct)),
            });
        }
    }

    /// Infer the type of an expression, pushing a `TypeError` for any definite
    /// mismatch found along the way.
    pub fn type_expr(
        e: &Expr,
        env: &TyEnv,
        reassigned: &HashSet<String>,
        errs: &mut Vec<TypeError>,
    ) -> Ty {
        match e {
            Expr::Int(..) => Ty::Int,
            Expr::Float(..) => Ty::Float,
            Expr::Str(..) => Ty::Str,
            Expr::Bool(..) => Ty::Bool,
            Expr::List { items, .. } => {
                for i in items {
                    type_expr(i, env, reassigned, errs);
                }
                Ty::List
            }
            Expr::Map { entries, .. } => {
                for (k, v) in entries {
                    type_expr(k, env, reassigned, errs);
                    type_expr(v, env, reassigned, errs);
                }
                Ty::Map
            }
            Expr::Ident(n, _) => env.get(n).copied().unwrap_or(Ty::Unknown),
            Expr::Unary { op, expr, span } => {
                let t = type_expr(expr, env, reassigned, errs);
                match op {
                    UnOp::Neg => {
                        if t != Ty::Unknown && t != Ty::Int && t != Ty::Float {
                            errs.push(TypeError {
                                span: *span,
                                msg: format!("unary `-` expects a number, got {}", name(t)),
                            });
                            Ty::Unknown
                        } else {
                            t
                        }
                    }
                    UnOp::Not => {
                        if t != Ty::Unknown && t != Ty::Bool {
                            errs.push(TypeError {
                                span: *span,
                                msg: format!("unary `!` expects a Bool, got {}", name(t)),
                            });
                        }
                        Ty::Bool
                    }
                }
            }
            Expr::Binary { op, lhs, rhs, span } => {
                let a = type_expr(lhs, env, reassigned, errs);
                let b = type_expr(rhs, env, reassigned, errs);
                match op {
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                        // A literal `0` divisor is always a runtime error (`x / 0`
                        // and `x % 0`): Int/0 is "division by zero", and any other
                        // left type makes the pairing a mismatch — every case
                        // errors, so flagging it never rejects a valid program. We
                        // only claim "division by zero" when the left side is an
                        // Int or unknown (an Int `0` with a Float/Str left is the
                        // mismatch the check below already reports).
                        if matches!(op, BinOp::Div | BinOp::Mod)
                            && matches!(rhs.as_ref(), Expr::Int(0, _))
                            && (a == Ty::Int || a == Ty::Unknown)
                        {
                            let what = if *op == BinOp::Div {
                                "division"
                            } else {
                                "modulo"
                            };
                            errs.push(TypeError {
                                span: *span,
                                msg: format!("integer {what} by zero"),
                            });
                            return Ty::Unknown;
                        }
                        if a != Ty::Unknown && b != Ty::Unknown && !arith_ok(*op, a, b) {
                            errs.push(TypeError {
                                span: *span,
                                msg: format!(
                                    "operator `{}` cannot combine {} and {}",
                                    op_sym(*op),
                                    name(a),
                                    name(b)
                                ),
                            });
                            return Ty::Unknown;
                        }
                        match (op, a, b) {
                            (BinOp::Add, Ty::Str, Ty::Str) => Ty::Str,
                            (_, Ty::Int, Ty::Int) => Ty::Int,
                            (_, Ty::Float, Ty::Float) => Ty::Float,
                            _ => Ty::Unknown,
                        }
                    }
                    BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                        Ty::Bool
                    }
                    BinOp::And | BinOp::Or => Ty::Bool,
                    BinOp::Coalesce => Ty::Unknown,
                }
            }
            Expr::If {
                cond, then, els, ..
            } => {
                let ct = type_expr(cond, env, reassigned, errs);
                check_cond(ct, cond, errs);
                let tt = type_block(then, env, reassigned, errs);
                match els {
                    Some(e) => {
                        let et = type_expr(e, env, reassigned, errs);
                        if tt == et {
                            tt
                        } else {
                            Ty::Unknown
                        }
                    }
                    None => Ty::Unknown,
                }
            }
            Expr::Block(b) => type_block(b, env, reassigned, errs),
            Expr::Assign { target, value, .. } => {
                type_expr(target, env, reassigned, errs);
                type_expr(value, env, reassigned, errs);
                Ty::Unknown
            }
            Expr::Call { callee, args, .. } => {
                type_expr(callee, env, reassigned, errs);
                for a in args {
                    type_expr(&a.value, env, reassigned, errs);
                }
                Ty::Unknown
            }
            Expr::Closure { params, body, .. } => {
                let mut cenv = env.clone();
                for p in params {
                    cenv.insert(p.name.clone(), Ty::Unknown);
                }
                type_expr(body, &cenv, reassigned, errs);
                Ty::Unknown
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                type_expr(scrutinee, env, reassigned, errs);
                for a in arms {
                    // pattern bindings have unknown type
                    let mut aenv = env.clone();
                    bind_pattern(&a.pat, &mut aenv);
                    if let Some(g) = &a.guard {
                        type_expr(g, &aenv, reassigned, errs);
                    }
                    type_expr(&a.body, &aenv, reassigned, errs);
                }
                Ty::Unknown
            }
            Expr::Field { base, .. } => {
                type_expr(base, env, reassigned, errs);
                Ty::Unknown
            }
            Expr::Index { base, index, .. } => {
                type_expr(base, env, reassigned, errs);
                type_expr(index, env, reassigned, errs);
                Ty::Unknown
            }
            Expr::Try { expr, .. } => {
                type_expr(expr, env, reassigned, errs);
                Ty::Unknown
            }
            Expr::Tuple { items, .. } => {
                for i in items {
                    type_expr(i, env, reassigned, errs);
                }
                Ty::Unknown
            }
            Expr::StructLit { fields, .. } => {
                for (_, v) in fields {
                    type_expr(v, env, reassigned, errs);
                }
                Ty::Unknown
            }
            Expr::Char(..) => Ty::Unknown,
        }
    }

    fn bind_pattern(p: &vela_ast::Pattern, env: &mut TyEnv) {
        use vela_ast::Pattern::*;
        match p {
            Bind(n, _) => {
                env.insert(n.clone(), Ty::Unknown);
            }
            Variant { bindings, .. } => {
                for f in bindings {
                    bind_pattern(f, env);
                }
            }
            _ => {}
        }
    }
}

// ---- lints: non-fatal style/quality warnings ----

/// Every lint `rule` slug `lints` can emit — the single source of truth for
/// `vela lint --list-rules` and config validation.
pub const RULES: &[&str] = &[
    "unused-let",
    "unreachable-code",
    "self-binding",
    "duplicate-key",
    "self-comparison",
    "constant-condition",
    "empty-block",
    "shadowed-let",
    "unreachable-match-arm",
    "self-assignment",
];

/// A one-line description of a lint rule slug, for `vela lint --explain <rule>`.
/// Every slug in `RULES` has one (checked by a test).
pub fn explain(rule: &str) -> Option<&'static str> {
    Some(match rule {
        "unused-let" => "a `let` binding whose name is never read (prefix with `_` to silence)",
        "unreachable-code" => "code following a `return` in the same block can never run",
        "self-binding" => "`let x = x` rebinds a name to itself and has no effect",
        "duplicate-key" => "the same literal key appears twice in one map literal",
        "self-comparison" => "comparing a value with itself (`x == x` / `x < x`) is a constant",
        "constant-condition" => "an `if` condition that is a literal `true` or `false`",
        "empty-block" => "an empty `if`/`else`/`while`/`for` body",
        "shadowed-let" => "a `let` that hides a name from an enclosing scope or a parameter",
        "unreachable-match-arm" => "a match arm following an unguarded catch-all `_` arm",
        "self-assignment" => "assigning a place to itself (`x = x` / `p.f = p.f`) has no effect",
        _ => return None,
    })
}

/// A lint warning (not an error — the program is still valid). `rule` is a
/// short stable slug (e.g. `"unused-let"`) so output and config can name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lint {
    pub span: Span,
    pub rule: &'static str,
    pub msg: String,
}

/// Collect lints over a program. Currently:
///   * **unused `let` bindings** — conservative: a binding is only flagged when
///     its name is read *nowhere* in the whole program (so it can't
///     false-positive across scopes), and names starting with `_` are treated as
///     intentionally unused.
///   * **unreachable code after `return`** — the first statement (or block tail)
///     that follows a `return` in the same block can never run.
///   * **self-binding** — `let x = x` rebinds a name to itself (a no-op).
///   * **duplicate map key** — the same literal key twice in one map literal.
///   * **self-comparison** — `x == x` / `x < x` etc. (a constant result).
///   * **constant-condition** — `if true` / `if false` (a constant branch).
///   * **empty-block** — an empty `if`/`else`/`while`/`for` body (does nothing).
///   * **unreachable-match-arm** — an arm after an unguarded catch-all `_` arm.
///   * **self-assignment** — `x = x` / `p.f = p.f` / `xs[i] = xs[i]` (a no-op).
pub fn lints(program: &Program) -> Vec<Lint> {
    let mut sc = Scan::default();
    for item in &program.items {
        match item {
            Item::Fn(f) => scan_block(&f.body, &mut sc),
            Item::Stmt(s) => scan_stmt(s, &mut sc),
            _ => {}
        }
    }
    let mut out = sc.dead; // unreachable-code lints
    for (name, span) in sc.lets {
        if !name.starts_with('_') && !sc.used.contains(&name) {
            out.push(Lint {
                span,
                rule: "unused-let",
                msg: format!("unused `let` binding `{name}` (prefix with `_` if intentional)"),
            });
        }
    }
    check_shadowing(program, &mut out);
    out
}

// ---- shadowed-let: a `let` that hides a name from an enclosing scope ----
//
// A separate pass with a scope stack (the flat `Scan` above can't see nesting).
// Only an *enclosing* scope counts, so two sibling blocks reusing a name — and
// a re-`let` in the same block — are not shadowing. `_`-prefixed names opt out.

fn check_shadowing(program: &Program, out: &mut Vec<Lint>) {
    for item in &program.items {
        match item {
            Item::Fn(f) => {
                // params form the function's outermost scope
                let params: HashSet<String> = f.params.iter().map(|p| p.name.clone()).collect();
                let mut stack = vec![params];
                shadow_block(&f.body, &mut stack, out);
            }
            Item::Stmt(s) => shadow_stmt(s, &mut vec![HashSet::new()], out),
            _ => {}
        }
    }
}

fn enclosing_has(stack: &[HashSet<String>], name: &str) -> bool {
    // every scope except the innermost (the one a new `let` lands in)
    stack
        .split_last()
        .is_some_and(|(_, outer)| outer.iter().any(|s| s.contains(name)))
}

fn pat_binds(p: &Pattern, out: &mut HashSet<String>) {
    match p {
        Pattern::Bind(n, _) => {
            out.insert(n.clone());
        }
        Pattern::Variant { bindings, .. } => {
            for b in bindings {
                pat_binds(b, out);
            }
        }
        _ => {}
    }
}

/// Scan a block in the current (already-pushed) scope: its `let`s land in the
/// innermost scope on the stack.
fn shadow_block(b: &Block, stack: &mut Vec<HashSet<String>>, out: &mut Vec<Lint>) {
    for s in &b.stmts {
        shadow_stmt(s, stack, out);
    }
    if let Some(t) = &b.tail {
        shadow_expr(t, stack, out);
    }
}

fn shadow_stmt(s: &Stmt, stack: &mut Vec<HashSet<String>>, out: &mut Vec<Lint>) {
    match s {
        Stmt::Let {
            name, value, span, ..
        } => {
            shadow_expr(value, stack, out); // value is evaluated before the binding exists
            if !name.starts_with('_') && enclosing_has(stack, name) {
                out.push(Lint {
                    span: *span,
                    rule: "shadowed-let",
                    msg: format!(
                        "`let {name}` shadows an outer `{name}` (prefix with `_` if intentional)"
                    ),
                });
            }
            if let Some(scope) = stack.last_mut() {
                scope.insert(name.clone());
            }
        }
        Stmt::While { cond, body, .. } => {
            shadow_expr(cond, stack, out);
            stack.push(HashSet::new());
            shadow_block(body, stack, out);
            stack.pop();
        }
        Stmt::For {
            var, iter, body, ..
        } => {
            shadow_expr(iter, stack, out);
            let mut scope = HashSet::new();
            scope.insert(var.clone());
            stack.push(scope);
            shadow_block(body, stack, out);
            stack.pop();
        }
        Stmt::Return { value, .. } => {
            if let Some(v) = value {
                shadow_expr(v, stack, out);
            }
        }
        Stmt::Expr(e) => shadow_expr(e, stack, out),
    }
}

fn shadow_expr(e: &Expr, stack: &mut Vec<HashSet<String>>, out: &mut Vec<Lint>) {
    match e {
        Expr::Unary { expr, .. } | Expr::Try { expr, .. } => shadow_expr(expr, stack, out),
        Expr::Binary { lhs, rhs, .. } => {
            shadow_expr(lhs, stack, out);
            shadow_expr(rhs, stack, out);
        }
        Expr::Call { callee, args, .. } => {
            shadow_expr(callee, stack, out);
            for a in args {
                shadow_expr(&a.value, stack, out);
            }
        }
        Expr::Field { base, .. } => shadow_expr(base, stack, out),
        Expr::Index { base, index, .. } => {
            shadow_expr(base, stack, out);
            shadow_expr(index, stack, out);
        }
        Expr::Assign { target, value, .. } => {
            shadow_expr(target, stack, out);
            shadow_expr(value, stack, out);
        }
        Expr::Closure { params, body, .. } => {
            let scope: HashSet<String> = params.iter().map(|p| p.name.clone()).collect();
            stack.push(scope);
            shadow_expr(body, stack, out);
            stack.pop();
        }
        Expr::If {
            cond, then, els, ..
        } => {
            shadow_expr(cond, stack, out);
            stack.push(HashSet::new());
            shadow_block(then, stack, out);
            stack.pop();
            if let Some(e) = els {
                shadow_expr(e, stack, out);
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            shadow_expr(scrutinee, stack, out);
            for arm in arms {
                let mut scope = HashSet::new();
                pat_binds(&arm.pat, &mut scope);
                stack.push(scope);
                if let Some(g) = &arm.guard {
                    shadow_expr(g, stack, out);
                }
                shadow_expr(&arm.body, stack, out);
                stack.pop();
            }
        }
        Expr::Block(b) => {
            stack.push(HashSet::new());
            shadow_block(b, stack, out);
            stack.pop();
        }
        Expr::List { items, .. } | Expr::Tuple { items, .. } => {
            for it in items {
                shadow_expr(it, stack, out);
            }
        }
        Expr::Map { entries, .. } => {
            for (k, v) in entries {
                shadow_expr(k, stack, out);
                shadow_expr(v, stack, out);
            }
        }
        Expr::StructLit { fields, .. } => {
            for (_, v) in fields {
                shadow_expr(v, stack, out);
            }
        }
        // leaves: literals, Ident
        _ => {}
    }
}

#[derive(Default)]
struct Scan {
    used: HashSet<String>,
    lets: Vec<(String, Span)>,
    dead: Vec<Lint>,
}

fn stmt_span(s: &Stmt) -> Span {
    match s {
        Stmt::Let { span, .. }
        | Stmt::Return { span, .. }
        | Stmt::While { span, .. }
        | Stmt::For { span, .. } => *span,
        Stmt::Expr(e) => e.span(),
    }
}

fn scan_block(b: &Block, sc: &mut Scan) {
    for (i, s) in b.stmts.iter().enumerate() {
        scan_stmt(s, sc);
        // first code after a `return` in this block is unreachable (flag once)
        if matches!(s, Stmt::Return { .. }) {
            let after = b
                .stmts
                .get(i + 1)
                .map(stmt_span)
                .or_else(|| b.tail.as_ref().map(|t| t.span()));
            if let Some(span) = after {
                sc.dead.push(Lint {
                    span,
                    rule: "unreachable-code",
                    msg: "unreachable code after `return`".to_string(),
                });
            }
            break;
        }
    }
    if let Some(t) = &b.tail {
        scan_expr(t, sc);
    }
}

fn scan_stmt(s: &Stmt, sc: &mut Scan) {
    match s {
        Stmt::Let {
            name, value, span, ..
        } => {
            sc.lets.push((name.clone(), *span));
            // `let x = x` rebinds a name to itself — a no-op.
            if matches!(value, Expr::Ident(n, _) if n == name) {
                sc.dead.push(Lint {
                    span: *span,
                    rule: "self-binding",
                    msg: format!("self-binding `let {name} = {name}` has no effect"),
                });
            }
            scan_expr(value, sc);
        }
        Stmt::Return { value, .. } => {
            if let Some(v) = value {
                scan_expr(v, sc);
            }
        }
        Stmt::While { cond, body, .. } => {
            scan_expr(cond, sc);
            if is_empty_block(body) {
                sc.dead.push(Lint {
                    span: body.span,
                    rule: "empty-block",
                    msg: "empty `while` body".to_string(),
                });
            }
            scan_block(body, sc);
        }
        Stmt::For { iter, body, .. } => {
            scan_expr(iter, sc);
            if is_empty_block(body) {
                sc.dead.push(Lint {
                    span: body.span,
                    rule: "empty-block",
                    msg: "empty `for` body".to_string(),
                });
            }
            scan_block(body, sc);
        }
        Stmt::Expr(e) => scan_expr(e, sc),
    }
}

fn scan_expr(e: &Expr, sc: &mut Scan) {
    match e {
        Expr::Ident(name, _) => {
            sc.used.insert(name.clone());
        }
        Expr::Unary { expr, .. } | Expr::Try { expr, .. } => scan_expr(expr, sc),
        Expr::Binary { op, lhs, rhs, span } => {
            // `x <cmp> x`: comparing a variable with itself is a constant.
            if matches!(
                op,
                BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
            ) {
                if let (Expr::Ident(a, _), Expr::Ident(b, _)) = (lhs.as_ref(), rhs.as_ref()) {
                    if a == b {
                        let always = matches!(op, BinOp::Eq | BinOp::Le | BinOp::Ge);
                        sc.dead.push(Lint {
                            span: *span,
                            rule: "self-comparison",
                            msg: format!("comparison of `{a}` with itself is always {always}"),
                        });
                    }
                }
            }
            scan_expr(lhs, sc);
            scan_expr(rhs, sc);
        }
        Expr::Call { callee, args, .. } => {
            scan_expr(callee, sc);
            for a in args {
                scan_expr(&a.value, sc);
            }
        }
        Expr::Field { base, .. } => scan_expr(base, sc),
        Expr::Index { base, index, .. } => {
            scan_expr(base, sc);
            scan_expr(index, sc);
        }
        Expr::Assign {
            target,
            value,
            span,
        } => {
            // `x = x` / `p.f = p.f` / `xs[i] = xs[i]`: assigning a place to
            // itself is a no-op. Only flagged when both sides are the identical
            // pure place (ident, or field/index chains with literal/ident
            // indices), so a side-effecting index like `xs[f()] = xs[f()]` is
            // left alone.
            if same_place(target, value) {
                sc.dead.push(Lint {
                    span: *span,
                    rule: "self-assignment",
                    msg: "assignment of a place to itself has no effect".to_string(),
                });
            }
            scan_expr(target, sc);
            scan_expr(value, sc);
        }
        Expr::Closure { body, .. } => scan_expr(body, sc),
        Expr::If {
            cond, then, els, ..
        } => {
            // `if true`/`if false`: the condition is a constant.
            if let Expr::Bool(b, _) = cond.as_ref() {
                sc.dead.push(Lint {
                    span: cond.span(),
                    rule: "constant-condition",
                    msg: format!("`if` condition is always {b}"),
                });
            }
            scan_expr(cond, sc);
            if is_empty_block(then) {
                sc.dead.push(Lint {
                    span: then.span,
                    rule: "empty-block",
                    msg: "empty `if` branch".to_string(),
                });
            }
            scan_block(then, sc);
            if let Some(e) = els {
                if let Expr::Block(b) = e.as_ref() {
                    if is_empty_block(b) {
                        sc.dead.push(Lint {
                            span: b.span,
                            rule: "empty-block",
                            msg: "empty `else` branch".to_string(),
                        });
                    }
                }
                scan_expr(e, sc);
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            scan_expr(scrutinee, sc);
            // An unguarded `_` or bare-binding arm matches everything, so any arm
            // after it can never run.
            let mut caught_all = false;
            for arm in arms {
                if caught_all {
                    sc.dead.push(Lint {
                        span: arm.span,
                        rule: "unreachable-match-arm",
                        msg: "match arm after a catch-all `_` arm can never run".to_string(),
                    });
                }
                if arm.guard.is_none()
                    && matches!(arm.pat, Pattern::Wildcard(_) | Pattern::Bind(_, _))
                {
                    caught_all = true;
                }
                if let Some(g) = &arm.guard {
                    scan_expr(g, sc);
                }
                scan_expr(&arm.body, sc);
            }
        }
        Expr::Block(b) => scan_block(b, sc),
        Expr::List { items, .. } | Expr::Tuple { items, .. } => {
            for i in items {
                scan_expr(i, sc);
            }
        }
        Expr::Map { entries, .. } => {
            let mut seen: HashSet<String> = HashSet::new();
            for (k, v) in entries {
                if let Some(key) = literal_key(k) {
                    if !seen.insert(key.clone()) {
                        sc.dead.push(Lint {
                            span: k.span(),
                            rule: "duplicate-key",
                            msg: format!("duplicate key {key} in map literal"),
                        });
                    }
                }
                scan_expr(k, sc);
                scan_expr(v, sc);
            }
        }
        Expr::StructLit { fields, .. } => {
            for (_, v) in fields {
                scan_expr(v, sc);
            }
        }
        Expr::Int(..) | Expr::Float(..) | Expr::Str(..) | Expr::Bool(..) | Expr::Char(..) => {}
    }
}

/// A block with no statements and no trailing expression — it does nothing.
fn is_empty_block(b: &Block) -> bool {
    b.stmts.is_empty() && b.tail.is_none()
}

/// Do two expressions denote the *same pure place*? True only for the identical
/// ident, or field/index chains built over one — with each index itself a pure,
/// equal literal or ident. Conservative on purpose: anything else (a call, an
/// arithmetic index) returns false, so a side-effecting assignment is never
/// mistaken for a no-op.
fn same_place(a: &Expr, b: &Expr) -> bool {
    match (a, b) {
        (Expr::Ident(x, _), Expr::Ident(y, _)) => x == y,
        (
            Expr::Field {
                base: ba, name: na, ..
            },
            Expr::Field {
                base: bb, name: nb, ..
            },
        ) => na == nb && same_place(ba, bb),
        (
            Expr::Index {
                base: ba,
                index: ia,
                ..
            },
            Expr::Index {
                base: bb,
                index: ib,
                ..
            },
        ) => same_place(ba, bb) && pure_index_eq(ia, ib),
        _ => false,
    }
}

/// Two index expressions that are equal and free of side effects (literals or a
/// bare ident), so reading then writing the same index is a genuine no-op.
fn pure_index_eq(a: &Expr, b: &Expr) -> bool {
    match (a, b) {
        (Expr::Int(x, _), Expr::Int(y, _)) => x == y,
        (Expr::Str(x, _), Expr::Str(y, _)) => x == y,
        (Expr::Ident(x, _), Expr::Ident(y, _)) => x == y,
        _ => false,
    }
}

/// A map key that is a compile-time constant (so duplicates can be detected),
/// normalized to a display string. Non-literal keys return `None`.
fn literal_key(e: &Expr) -> Option<String> {
    match e {
        Expr::Str(s, _) => Some(format!("{s:?}")),
        Expr::Int(n, _) => Some(n.to_string()),
        Expr::Bool(b, _) => Some(b.to_string()),
        Expr::Char(c, _) => Some(format!("'{c}'")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(src: &str) -> Program {
        vela_parser::parse(src).expect("parse")
    }

    #[test]
    fn accepts_correct_arity() {
        let p = parse("fn add(a, b) { a + b }\nfn main() { add(1, 2) }");
        assert!(check(&p).is_ok());
    }

    #[test]
    fn duplicate_declarations_are_rejected() {
        // duplicate parameter name
        let e = check(&parse("fn f(a, a) { a }\nfn main() { 0 }")).unwrap_err();
        assert!(
            e.iter().any(|x| x.msg.contains("duplicate parameter `a`")),
            "got: {e:?}"
        );
        // duplicate type name (two structs, or struct+enum sharing a name)
        let e = check(&parse(
            "struct P { x: Int }\nstruct P { y: Int }\nfn main() { 0 }",
        ))
        .unwrap_err();
        assert!(
            e.iter()
                .any(|x| x.msg.contains("duplicate type definition `P`")),
            "got: {e:?}"
        );
        // duplicate enum variant
        let e = check(&parse("enum E { A, A }\nfn main() { 0 }")).unwrap_err();
        assert!(
            e.iter()
                .any(|x| x.msg.contains("duplicate variant `A` in enum `E`")),
            "got: {e:?}"
        );
        // clean declarations pass
        assert!(check(&parse(
            "struct P { x: Int }\nenum E { A, B }\nfn f(a, b) { a + b }\nfn main() { f(1, 2) }"
        ))
        .is_ok());
    }

    #[test]
    fn duplicate_function_definition_is_rejected() {
        // Two `fn f` silently shadow each other in the resolver — flag it.
        let p = parse("fn f() { 1 }\nfn f() { 2 }\nfn main() { f() }");
        let errs = check(&p).expect_err("duplicate fn should be an error");
        assert!(
            errs.iter()
                .any(|e| e.msg.contains("duplicate definition of function `f`")),
            "expected a duplicate-fn error, got: {errs:?}"
        );
        // a single definition of each name is fine
        assert!(check(&parse(
            "fn f() { 1 }\nfn g() { 2 }\nfn main() { f() + g() }"
        ))
        .is_ok());
    }

    #[test]
    fn duplicate_fn_error_points_at_header_and_cites_first() {
        let src = "fn f() { 1 }\nfn f() { 2 }\nfn main() { f() }";
        let errs = check(&parse(src)).unwrap_err();
        let e = errs
            .iter()
            .find(|e| e.msg.contains("duplicate definition of function `f`"))
            .expect("duplicate-fn error");
        // message cites where `f` was first defined
        assert!(e.msg.contains("already defined at byte"), "got: {}", e.msg);
        // span is the `fn f() ` header of the *second* definition, not its body
        let (s, t) = (e.span.start as usize, e.span.end as usize);
        assert!(t <= src.len(), "span in-bounds");
        let text = &src[s..t];
        assert!(text.starts_with("fn f"), "header span, got: {text:?}");
        assert!(!text.contains('2'), "body excluded, got: {text:?}");
    }

    #[test]
    fn duplicate_type_error_points_at_header_and_cites_first() {
        let src = "struct P { x: Int }\nstruct P { y: Int }\nfn main() { 0 }";
        let errs = check(&parse(src)).unwrap_err();
        let e = errs
            .iter()
            .find(|e| e.msg.contains("duplicate type definition `P`"))
            .expect("duplicate-type error");
        assert!(e.msg.contains("already defined at byte"), "got: {}", e.msg);
        // span is the `struct P {` header of the second decl, not its fields
        let (s, t) = (e.span.start as usize, e.span.end as usize);
        assert!(t <= src.len(), "span in-bounds");
        let text = &src[s..t];
        assert!(text.starts_with("struct P"), "header span, got: {text:?}");
        assert!(!text.contains('y'), "fields excluded, got: {text:?}");
    }

    #[test]
    fn rejects_too_few_and_too_many() {
        let few = parse("fn add(a, b) { a + b }\nfn main() { add(1) }");
        assert!(check(&few).is_err());
        let many = parse("fn add(a, b) { a + b }\nfn main() { add(1, 2, 3) }");
        assert!(check(&many).is_err());
    }

    #[test]
    fn arity_error_shows_the_signature() {
        let p = parse("fn add(a, b) { a + b }\nfn main() { add(1) }");
        let errs = check(&p).unwrap_err();
        assert!(
            errs[0]
                .msg
                .contains("help: `add` is defined as `add(a, b)`"),
            "got: {}",
            errs[0].msg
        );
        // a defaulted param is shown as `name = …`
        let p2 = parse("fn greet(name, greeting = \"hi\") { greeting }\nfn main() { greet() }");
        assert!(check(&p2).unwrap_err()[0]
            .msg
            .contains("`greet(name, greeting = …)`"));
    }

    #[test]
    fn default_params_set_the_minimum() {
        let p = parse("fn greet(name, greeting = \"hi\") { greeting }\nfn main() { greet(\"x\") }");
        assert!(check(&p).is_ok(), "omitting a defaulted arg is fine");
        let p2 = parse("fn greet(name, greeting = \"hi\") { greeting }\nfn main() { greet() }");
        assert!(check(&p2).is_err(), "the non-default arg is still required");
    }

    #[test]
    fn a_shadowing_binding_disables_the_check() {
        // `f` is a local holding a closure, not the top-level fn — don't flag.
        let p = parse("fn f(a, b) { a }\nfn main() { let f = |x| x\n f(1) }");
        assert!(check(&p).is_ok());
    }

    #[test]
    fn named_args_are_not_arity_checked() {
        let p = parse("fn add(a, b) { a + b }\nfn main() { add(a: 1) }");
        assert!(check(&p).is_ok());
    }

    #[test]
    fn lints_flag_unused_let() {
        let p = parse("fn main() {\n  let x = 1\n  let y = 2\n  print(y)\n}");
        let ls = lints(&p);
        assert_eq!(ls.len(), 1, "only x is unused");
        assert!(ls[0].msg.contains("`x`"));
    }

    fn by_rule<'a>(ls: &'a [Lint], rule: &str) -> Vec<&'a Lint> {
        ls.iter().filter(|l| l.rule == rule).collect()
    }

    #[test]
    fn shadowed_let_flags_inner_hiding_outer() {
        // inner `let x` in the then-block hides the outer `let x`
        let p = parse("fn f(cond) {\n  let x = 1\n  if cond {\n    let x = 2\n    x\n  } else {\n    x\n  }\n}");
        let ls = lints(&p);
        let sh = by_rule(&ls, "shadowed-let");
        assert_eq!(sh.len(), 1, "exactly one shadow");
        assert!(sh[0].msg.contains("`let x` shadows"));
    }

    #[test]
    fn shadowed_let_ignores_siblings_and_underscore() {
        // two sibling branches reusing `x` are separate scopes — not shadowing
        let siblings =
            parse("fn f(cond) {\n  if cond {\n    let x = 1\n    x\n  } else {\n    let x = 2\n    x\n  }\n}");
        let sls = lints(&siblings);
        assert!(by_rule(&sls, "shadowed-let").is_empty());
        // `_`-prefixed names opt out
        let under =
            parse("fn f(cond) {\n  let _x = 1\n  if cond {\n    let _x = 2\n    _x\n  } else {\n    _x\n  }\n}");
        let uls = lints(&under);
        assert!(by_rule(&uls, "shadowed-let").is_empty());
    }

    #[test]
    fn lints_ignore_used_and_underscore() {
        let p = parse("fn main() {\n  let used = 1\n  let _ignored = 2\n  print(used)\n}");
        assert!(lints(&p).is_empty());
    }

    #[test]
    fn lints_count_use_in_any_expression_position() {
        // used in a call arg, a binary op, and an index — all count as uses
        let p = parse("fn main() {\n  let a = 1\n  let b = 2\n  let c = [0]\n  print(a + c[b])\n}");
        assert!(lints(&p).is_empty());
    }

    #[test]
    fn lints_flag_unreachable_after_return() {
        let p = parse("fn f() {\n  return 1\n  print(\"never\")\n}");
        let ls = lints(&p);
        assert_eq!(ls.len(), 1);
        assert!(ls[0].msg.contains("unreachable"));
    }

    #[test]
    fn lints_return_as_last_stmt_is_fine() {
        // a return with nothing after it in the block is not unreachable code
        let p = parse("fn f() {\n  let x = 1\n  return x\n}");
        assert!(lints(&p).is_empty());
    }

    #[test]
    fn lints_unreachable_detected_in_nested_block() {
        let p = parse("fn f(c) {\n  if c {\n    return 1\n    print(\"dead\")\n  }\n  2\n}");
        let ls = lints(&p);
        assert_eq!(ls.len(), 1);
        assert!(ls[0].msg.contains("unreachable"));
    }

    #[test]
    fn lints_flag_self_binding() {
        let p = parse("fn f(x) {\n  let x = x\n  x\n}");
        let ls = lints(&p);
        assert_eq!(ls.len(), 1);
        assert!(ls[0].msg.contains("self-binding"));
    }

    #[test]
    fn lints_normal_binding_is_not_self_binding() {
        let p = parse("fn f(y) {\n  let x = y\n  x\n}");
        assert!(lints(&p).is_empty());
    }

    #[test]
    fn lints_flag_duplicate_map_key() {
        let p = parse("fn f() {\n  let m = { \"a\": 1, \"b\": 2, \"a\": 3 }\n  m\n}");
        let ls = lints(&p);
        assert_eq!(ls.len(), 1);
        assert!(ls[0].msg.contains("duplicate key"));
    }

    #[test]
    fn lints_distinct_map_keys_are_fine() {
        let p = parse("fn f() {\n  let m = { \"a\": 1, \"b\": 2 }\n  m\n}");
        assert!(lints(&p).is_empty());
    }

    #[test]
    fn lints_flag_self_assignment() {
        // bare ident
        let id = parse("fn f(x) {\n  x = x\n  x\n}");
        let ls = lints(&id);
        assert_eq!(ls.len(), 1, "got {ls:?}");
        assert_eq!(ls[0].rule, "self-assignment");
        // field place
        let fld = parse("fn f(p) {\n  p.a = p.a\n  p\n}");
        assert_eq!(lints(&fld).len(), 1);
        // index place with a literal index
        let idx = parse("fn f(xs) {\n  xs[0] = xs[0]\n  xs\n}");
        assert_eq!(lints(&idx).len(), 1);
    }

    #[test]
    fn lints_real_assignment_is_not_self_assignment() {
        // different rhs, different field, different index, and a call index
        // (side-effecting) must all stay clean.
        let p = parse(
            "fn f(x, y, p, xs) {\n  x = y\n  p.a = p.b\n  xs[0] = xs[1]\n  xs[g()] = xs[g()]\n  x\n}\nfn g() { 0 }",
        );
        assert!(
            lints(&p).iter().all(|l| l.rule != "self-assignment"),
            "got {:?}",
            lints(&p)
        );
    }

    #[test]
    fn lints_flag_self_comparison() {
        let eq = parse("fn f(x) {\n  if x == x { 1 } else { 0 }\n}");
        let ls = lints(&eq);
        assert_eq!(ls.len(), 1);
        assert!(ls[0].msg.contains("with itself is always true"));
        // `<` with itself is always false
        let lt = parse("fn f(x) {\n  if x < x { 1 } else { 0 }\n}");
        assert!(lints(&lt)[0].msg.contains("always false"));
    }

    #[test]
    fn lints_different_operands_are_fine() {
        let p = parse("fn f(x, y) {\n  if x == y { 1 } else { 0 }\n}");
        assert!(lints(&p).is_empty());
    }

    #[test]
    fn lints_flag_constant_condition() {
        let p = parse("fn f() {\n  if true { 1 } else { 0 }\n}");
        let ls = lints(&p);
        assert_eq!(ls.len(), 1);
        assert_eq!(ls[0].rule, "constant-condition");
        assert!(ls[0].msg.contains("always true"));
    }

    #[test]
    fn lints_variable_condition_is_fine() {
        let p = parse("fn f(c) {\n  if c { 1 } else { 0 }\n}");
        assert!(lints(&p).is_empty());
    }

    #[test]
    fn lints_flag_empty_blocks() {
        let if_empty = parse("fn f(c) {\n  if c { } else { print(1) }\n}");
        let ls = lints(&if_empty);
        assert_eq!(ls.len(), 1);
        assert_eq!(ls[0].rule, "empty-block");
        assert!(ls[0].msg.contains("`if` branch"));

        let while_empty = parse("fn f(c) {\n  while c { }\n}");
        assert!(lints(&while_empty)[0].msg.contains("`while` body"));
    }

    #[test]
    fn every_emitted_rule_is_in_the_rules_list() {
        // a program that trips several rules at once
        let src = "fn f(x) {\n  let d = 1\n  let x = x\n  if true { } else { 0 }\n  return x\n  print(x)\n}";
        let ls = lints(&parse(src));
        assert!(!ls.is_empty());
        for l in &ls {
            assert!(
                RULES.contains(&l.rule),
                "rule `{}` missing from RULES",
                l.rule
            );
        }
    }

    #[test]
    fn every_rule_has_an_explanation() {
        for r in RULES {
            assert!(
                explain(r).is_some(),
                "rule `{r}` has no --explain description"
            );
        }
        assert!(explain("no-such-rule").is_none());
    }

    #[test]
    fn lints_unreachable_match_arm_after_catch_all() {
        // an arm after an unguarded `_` can never run
        let p = parse("fn f(e) {\n  match e {\n    _ => 0,\n    1 => 1,\n  }\n}");
        assert!(
            lints(&p).iter().any(|l| l.rule == "unreachable-match-arm"),
            "an arm after `_` should be flagged, got: {:?}",
            lints(&p)
        );
        // `_` as the last arm is fine — nothing after it
        let ok = parse("fn f(e) {\n  match e {\n    1 => 1,\n    _ => 0,\n  }\n}");
        assert!(
            !ok.items.is_empty() && !lints(&ok).iter().any(|l| l.rule == "unreachable-match-arm"),
            "a trailing `_` must not be flagged"
        );
        // a *guarded* catch-all doesn't match unconditionally, so a later arm is reachable
        let guarded = parse("fn f(e) {\n  match e {\n    x if x == 1 => 1,\n    _ => 0,\n  }\n}");
        assert!(
            !lints(&guarded)
                .iter()
                .any(|l| l.rule == "unreachable-match-arm"),
            "a guarded binding arm is not a catch-all"
        );
    }

    #[test]
    fn lints_empty_scene_children_list_is_not_a_block() {
        // a component with an empty `children: []` is a List literal, not a
        // block body — it must not trip the empty-block rule.
        let p = parse("fn f() {\n  let box = { \"type\": \"row\", \"children\": [] }\n  box\n}");
        assert!(lints(&p).is_empty());
    }

    // ---- local type inference ----

    fn type_errs(src: &str) -> Vec<String> {
        match check(&parse(src)) {
            Ok(()) => vec![],
            Err(e) => e.into_iter().map(|x| x.msg).collect(),
        }
    }

    #[test]
    fn flags_definite_arithmetic_type_errors() {
        // Int + Str — a runtime error, caught statically.
        assert!(
            type_errs("fn main() { let x = 5\n  x + \"hi\" }")
                .iter()
                .any(|m| m.contains("`+` cannot combine Int and Str")),
            "Int + Str should be flagged"
        );
        // mixed Int/Float is a runtime error (no implicit coercion).
        assert!(
            type_errs("fn main() { 1 + 2.0 }")
                .iter()
                .any(|m| m.contains("cannot combine Int and Float")),
            "mixed Int/Float should be flagged"
        );
        // `%` is Int-only.
        assert!(
            type_errs("fn main() { 1.0 % 2.0 }")
                .iter()
                .any(|m| m.contains("`%` cannot combine Float and Float")),
            "Float %% should be flagged"
        );
    }

    #[test]
    fn flags_literal_division_or_modulo_by_zero() {
        // a literal `0` divisor always errors at runtime
        assert!(
            type_errs("fn main() { let n = 5\n  n / 0 }")
                .iter()
                .any(|m| m.contains("integer division by zero")),
            "x / 0 should be flagged"
        );
        assert!(
            type_errs("fn main() { 5 % 0 }")
                .iter()
                .any(|m| m.contains("integer modulo by zero")),
            "x % 0 should be flagged"
        );
        // a float divisor of 0.0 is valid (yields inf) — must NOT be flagged
        assert_eq!(
            type_errs("fn main() { let x = 1.0\n  x / 0.0 }"),
            Vec::<String>::new(),
            "float / 0.0 is inf, not an error"
        );
        // a zero held in a variable is not a literal `0` — not caught statically
        assert_eq!(
            type_errs("fn main() { let z = 0\n  5 / z }"),
            Vec::<String>::new(),
            "only a literal 0 divisor is flagged, not a variable"
        );
    }

    #[test]
    fn flags_non_bool_conditions_and_bad_unary() {
        assert!(
            type_errs("fn main() { if 5 { 1 } else { 2 } }")
                .iter()
                .any(|m| m.contains("condition must be a Bool, got Int")),
            "non-Bool if condition should be flagged"
        );
        assert!(
            type_errs("fn main() { !42 }")
                .iter()
                .any(|m| m.contains("unary `!` expects a Bool")),
            "!Int should be flagged"
        );
        assert!(
            type_errs("fn main() { let s = \"x\"\n  0 - s }")
                .iter()
                .any(|m| m.contains("`-` cannot combine Int and Str")),
            "Int - Str should be flagged"
        );
    }

    #[test]
    fn sound_never_flags_valid_or_unknown_typed_programs() {
        // valid arithmetic + string concat
        assert_eq!(
            type_errs(
                "fn main() { let a = \"x\"\n  let b = \"y\"\n  a + b\n  1 + 2\n  1.5 * 2.0 }"
            ),
            Vec::<String>::new()
        );
        // a parameter is Unknown — never flagged even though it's used in arith
        assert_eq!(
            type_errs("fn f(n) { n + \"maybe a string\" }\nfn main() { f(1) }"),
            Vec::<String>::new()
        );
        // a reassigned variable is Unknown (it may hold more than one type)
        assert_eq!(
            type_errs("fn main() { let mut x = 5\n  x = \"now a string\"\n  x + \"!\" }"),
            Vec::<String>::new(),
            "a reassigned var must be treated as Unknown, not Int"
        );
        // a call result is Unknown
        assert_eq!(
            type_errs("fn main() { let n = len([1, 2])\n  if n { 1 } else { 2 } }"),
            Vec::<String>::new()
        );
        // an inner-scope `let` must not leak its type to an outer use
        assert_eq!(
            type_errs(
                "fn main() { let x = 1\n  if true { let x = \"s\"\n  x } else { \"t\" }\n  x + 2 }"
            ),
            Vec::<String>::new(),
            "inner `let x` (Str) must not poison the outer `x` (Int) + 2"
        );
    }
}
