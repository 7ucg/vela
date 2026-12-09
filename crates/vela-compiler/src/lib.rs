//! vela-compiler — lowers the AST (ADR 0004 subset) to stack bytecode.
//!
//! Name resolution is folded in here (no separate typechecker in M1): an
//! identifier resolves, in order, to a local, a captured upvalue, a top-level
//! function, an enum variant constructor, or a native capability. Unknown names
//! are a compile error with a span. `for` desugars to `while` + index + `len`.
//!
//! Known M1 shortcuts (type checking will tighten these later):
//! - char literals compile to one-char strings; tuples compile to lists.
//! - `?` / `??` dispatch on the variant *name* (Ok/Some = success) at runtime,
//!   since there is no static type to pick Option-vs-Result semantics.
//! - non-exhaustive `match` yields Unit instead of being rejected.

use std::collections::HashMap;

use vela_ast::{
    BinOp, Block, Expr, FnDecl, Item, Param, Pattern, Program as AstProgram, Span, Stmt, UnOp,
};
use vela_bytecode::{Const, Func, Op, Program};

/// Native capability names, used to resolve calls. This is the full set of
/// names callable without a user `fn`: the stateless natives `vela-std`
/// registers (which must all appear here), PLUS the forms the VM handles
/// intrinsically (`spawn`/`wait`/`signal`/`read`/`write`/`effect`/`computed`/
/// `filter`/`fold` — reactivity + cooperative tasks, matched by name in
/// `velavm`, not registered in `vela-std`). The invariant is checked by
/// `vela-std`'s `native_names_stay_in_sync_with_the_compiler_resolver` test.
pub const NATIVE_NAMES: &[&str] = &[
    "print",
    "to_str",
    "len",
    "push",
    "range",
    "upper",
    "lower",
    "split",
    "join",
    "contains",
    "index_of",
    "parse_int",
    "hex_color",
    "abs",
    "min",
    "max",
    "clamp",
    "sqrt",
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan",
    "atan2",
    "pi",
    "map",
    "set",
    "get",
    "has",
    "keys",
    "values",
    "read_file",
    "write_file",
    "file_exists",
    "env",
    "args",
    "json_parse",
    "json_stringify",
    "now_millis",
    "sleep_ms",
    "http_get",
    "recall",
    "remember",
    "trim",
    "replace",
    "starts_with",
    "ends_with",
    "repeat",
    "pad_start",
    "pad_end",
    "floor",
    "ceil",
    "round",
    "pow",
    "to_float",
    "to_int",
    "reverse",
    "sort",
    "sum",
    "slice",
    "first",
    "last",
    "layout",
    "text_width",
    "text_wrap",
    "hit_test",
    "pointer_events",
    "pointer_route",
    "pointer_press",
    "pointer_release",
    "pointer_key",
    "scene_tree",
    "type_of",
    // cooperative tasks — intercepted by the VM, not registered in vela-std
    "spawn",
    "wait",
    // Velora reactive core — intercepted by the VM
    "signal",
    "read",
    "write",
    "effect",
    "computed",
    // higher-order list ops — intercepted by the VM (call the closure per item)
    "filter",
    "fold",
];

pub struct CompileError {
    pub msg: String,
    pub span: Span,
}

pub fn compile(ast: &AstProgram) -> Result<Program, CompileError> {
    Compiler::new().run(ast)
}

/// Compile, declaring `extra_natives` as additional native names a host will
/// register on the VM at runtime (e.g. `frame`), so calls to them resolve
/// instead of failing name resolution as undefined.
pub fn compile_with_natives(
    ast: &AstProgram,
    extra_natives: &[&str],
) -> Result<Program, CompileError> {
    Compiler::with_natives(extra_natives).run(ast)
}

#[derive(Clone)]
enum Upval {
    ParentLocal(u16),
    ParentUpval(u16),
}

struct Frame {
    func: Func,
    scopes: Vec<HashMap<String, u16>>,
    next_slot: u16,
    upvals: Vec<Upval>,
    upval_map: HashMap<String, u16>,
}

impl Frame {
    fn new(name: impl Into<String>, arity: u16) -> Self {
        Frame {
            func: Func {
                name: name.into(),
                arity,
                n_locals: 0,
                code: Vec::new(),
                consts: Vec::new(),
            },
            scopes: vec![HashMap::new()],
            next_slot: 0,
            upvals: Vec::new(),
            upval_map: HashMap::new(),
        }
    }
}

#[derive(Clone)]
struct VariantInfo {
    enum_name: String,
    tag: u32,
    arity: usize,
}

struct Compiler {
    prog: Program,
    frames: Vec<Frame>,
    fns: HashMap<String, u32>,
    variants: HashMap<String, VariantInfo>,
    /// Extra native names a host declares (beyond `NATIVE_NAMES`), so a call to
    /// a host-provided native resolves instead of erroring as undefined.
    extra_natives: Vec<String>,
}

type CR<T> = Result<T, CompileError>;

/// Levenshtein edit distance (two-row DP), for the `did you mean` hint.
fn lev(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for (i, &ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let cost = if ca == cb { 0 } else { 1 };
            cur[j + 1] = (prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn err<T>(span: Span, msg: impl Into<String>) -> CR<T> {
    Err(CompileError {
        msg: msg.into(),
        span,
    })
}

impl Compiler {
    fn new() -> Self {
        let mut variants = HashMap::new();
        // built-in Option / Result
        let builtin = [
            ("None", "Option", 0, 0),
            ("Some", "Option", 1, 1),
            ("Ok", "Result", 0, 1),
            ("Err", "Result", 1, 1),
        ];
        for (v, e, tag, arity) in builtin {
            variants.insert(
                v.to_string(),
                VariantInfo {
                    enum_name: e.to_string(),
                    tag,
                    arity,
                },
            );
        }
        Compiler {
            prog: Program {
                funcs: Vec::new(),
                entry: 0,
            },
            frames: Vec::new(),
            fns: HashMap::new(),
            variants,
            extra_natives: Vec::new(),
        }
    }

    fn with_natives(extra: &[&str]) -> Self {
        let mut c = Self::new();
        c.extra_natives = extra.iter().map(|s| s.to_string()).collect();
        c
    }

    fn run(mut self, ast: &AstProgram) -> CR<Program> {
        // Gather declarations: named fns, enums (for variant constructors),
        // and top-level statements (which become `main`'s body).
        let mut named: Vec<&FnDecl> = Vec::new();
        let mut top_stmts: Vec<Stmt> = Vec::new();
        for item in &ast.items {
            match item {
                Item::Fn(f) => named.push(f),
                Item::Enum(e) => {
                    for (tag, v) in e.variants.iter().enumerate() {
                        self.variants.insert(
                            v.name.clone(),
                            VariantInfo {
                                enum_name: e.name.clone(),
                                tag: tag as u32,
                                arity: v.payload.len(),
                            },
                        );
                    }
                }
                Item::Struct(_) | Item::Use(_) => {}
                Item::Stmt(s) => top_stmts.push(s.clone()),
            }
        }

        let has_main = named.iter().any(|f| f.name == "main");
        if !top_stmts.is_empty() && has_main {
            return err(
                named.iter().find(|f| f.name == "main").unwrap().span,
                "both a `main` function and top-level statements are present; use one",
            );
        }

        // Reserve function indices (named fns first, then synthetic main).
        for (i, f) in named.iter().enumerate() {
            self.fns.insert(f.name.clone(), i as u32);
            self.prog.funcs.push(placeholder(&f.name));
        }
        let synth_main_idx = named.len() as u32;
        if !top_stmts.is_empty() {
            self.fns.insert("main".into(), synth_main_idx);
            self.prog.funcs.push(placeholder("main"));
        }

        self.prog.entry = *self.fns.get("main").ok_or(CompileError {
            msg: "no `main` function".into(),
            span: Span::new(0, 0),
        })? as usize;

        // Compile named fns into their reserved slots.
        for f in &named {
            let idx = self.fns[&f.name] as usize;
            let func = self.compile_fn(&f.name, &f.params, &f.body)?;
            self.prog.funcs[idx] = func;
        }
        // Compile synthetic main from top-level statements.
        if !top_stmts.is_empty() {
            let body = Block {
                stmts: top_stmts,
                tail: None,
                span: Span::new(0, 0),
            };
            let func = self.compile_fn("main", &[], &body)?;
            self.prog.funcs[synth_main_idx as usize] = func;
        }

        Ok(self.prog)
    }

    fn compile_fn(&mut self, name: &str, params: &[Param], body: &Block) -> CR<Func> {
        let mut frame = Frame::new(name, params.len() as u16);
        for p in params {
            let slot = frame.next_slot;
            frame.next_slot += 1;
            frame.scopes[0].insert(p.name.clone(), slot);
        }
        self.frames.push(frame);
        self.block_value(body)?;
        self.emit(Op::Return);
        let mut frame = self.frames.pop().unwrap();
        frame.func.n_locals = frame.next_slot;
        Ok(frame.func)
    }

    // ---- frame helpers (operate on the current frame) ----

    fn cur(&mut self) -> &mut Frame {
        self.frames.last_mut().unwrap()
    }
    fn emit(&mut self, op: Op) -> usize {
        let code = &mut self.cur().func.code;
        code.push(op);
        code.len() - 1
    }
    fn here(&mut self) -> usize {
        self.cur().func.code.len()
    }
    fn konst(&mut self, c: Const) -> u32 {
        self.cur().func.konst(c)
    }
    fn push_int(&mut self, n: i64) {
        let k = self.konst(Const::Int(n));
        self.emit(Op::Const(k));
    }
    fn push_str(&mut self, s: &str) {
        let k = self.konst(Const::Str(s.to_string()));
        self.emit(Op::Const(k));
    }
    fn declare(&mut self, name: &str) -> u16 {
        let slot = self.cur().next_slot;
        self.cur().next_slot += 1;
        self.cur()
            .scopes
            .last_mut()
            .unwrap()
            .insert(name.to_string(), slot);
        slot
    }
    fn fresh(&mut self) -> u16 {
        let slot = self.cur().next_slot;
        self.cur().next_slot += 1;
        slot
    }
    fn scope_enter(&mut self) {
        self.cur().scopes.push(HashMap::new());
    }
    fn scope_exit(&mut self) {
        self.cur().scopes.pop();
    }

    /// Patch a previously emitted jump at `at` to target `to`.
    fn patch(&mut self, at: usize, to: usize) {
        let d = to as i32 - at as i32;
        let op = &mut self.cur().func.code[at];
        *op = match op {
            Op::Jump(_) => Op::Jump(d),
            Op::JumpIfFalse(_) => Op::JumpIfFalse(d),
            _ => unreachable!("patching a non-jump"),
        };
    }

    // ---- name resolution ----

    fn find_local(&self, fi: usize, name: &str) -> Option<u16> {
        for scope in self.frames[fi].scopes.iter().rev() {
            if let Some(s) = scope.get(name) {
                return Some(*s);
            }
        }
        None
    }

    fn resolve_upval(&mut self, fi: usize, name: &str) -> Option<u16> {
        if fi == 0 {
            return None;
        }
        if let Some(&u) = self.frames[fi].upval_map.get(name) {
            return Some(u);
        }
        if let Some(slot) = self.find_local(fi - 1, name) {
            return Some(self.add_upval(fi, name, Upval::ParentLocal(slot)));
        }
        if let Some(pu) = self.resolve_upval(fi - 1, name) {
            return Some(self.add_upval(fi, name, Upval::ParentUpval(pu)));
        }
        None
    }

    fn add_upval(&mut self, fi: usize, name: &str, uv: Upval) -> u16 {
        let idx = self.frames[fi].upvals.len() as u16;
        self.frames[fi].upvals.push(uv);
        self.frames[fi].upval_map.insert(name.to_string(), idx);
        idx
    }

    fn is_native(&self, name: &str) -> bool {
        NATIVE_NAMES.contains(&name) || self.extra_natives.iter().any(|n| n == name)
    }

    // ---- statements ----

    fn block_stmts(&mut self, b: &Block) -> CR<()> {
        // compile a block for effect (value discarded)
        self.scope_enter();
        for s in &b.stmts {
            self.stmt(s)?;
        }
        if let Some(tail) = &b.tail {
            self.expr(tail)?;
            self.emit(Op::Pop);
        }
        self.scope_exit();
        Ok(())
    }

    fn block_value(&mut self, b: &Block) -> CR<()> {
        // compile a block leaving exactly one value on the stack
        self.scope_enter();
        for s in &b.stmts {
            self.stmt(s)?;
        }
        match &b.tail {
            Some(tail) => self.expr(tail)?,
            None => {
                self.emit(Op::Unit);
            }
        }
        self.scope_exit();
        Ok(())
    }

    fn stmt(&mut self, s: &Stmt) -> CR<()> {
        match s {
            Stmt::Let { name, value, .. } => {
                self.expr(value)?;
                let slot = self.declare(name);
                self.emit(Op::StoreLocal(slot));
            }
            Stmt::Return { value, .. } => {
                match value {
                    Some(e) => self.expr(e)?,
                    None => {
                        self.emit(Op::Unit);
                    }
                }
                self.emit(Op::Return);
            }
            Stmt::While { cond, body, .. } => {
                let top = self.here();
                self.expr(cond)?;
                let jf = self.emit(Op::JumpIfFalse(0));
                self.block_stmts(body)?;
                let back = self.emit(Op::Jump(0));
                self.patch(back, top);
                let end = self.here();
                self.patch(jf, end);
            }
            Stmt::For {
                var, iter, body, ..
            } => {
                // it = iter; idx = 0; while idx < len(it) { var = it[idx]; body; idx += 1 }
                self.expr(iter)?;
                let it = self.fresh();
                self.emit(Op::StoreLocal(it));
                self.push_int(0);
                let idx = self.fresh();
                self.emit(Op::StoreLocal(idx));

                let top = self.here();
                self.emit(Op::LoadLocal(idx));
                self.emit(Op::LoadLocal(it));
                let len_k = self.konst(Const::Str("len".into()));
                self.emit(Op::CallNative(len_k, 1));
                self.emit(Op::Lt);
                let jf = self.emit(Op::JumpIfFalse(0));

                self.scope_enter();
                self.emit(Op::LoadLocal(it));
                self.emit(Op::LoadLocal(idx));
                self.emit(Op::Index);
                let vslot = self.declare(var);
                self.emit(Op::StoreLocal(vslot));
                for s in &body.stmts {
                    self.stmt(s)?;
                }
                if let Some(tail) = &body.tail {
                    self.expr(tail)?;
                    self.emit(Op::Pop);
                }
                self.scope_exit();

                self.emit(Op::LoadLocal(idx));
                self.push_int(1);
                self.emit(Op::Add);
                self.emit(Op::StoreLocal(idx));
                let back = self.emit(Op::Jump(0));
                self.patch(back, top);
                let end = self.here();
                self.patch(jf, end);
            }
            Stmt::Expr(e) => {
                self.expr(e)?;
                self.emit(Op::Pop);
            }
        }
        Ok(())
    }

    // ---- expressions (each leaves one value) ----

    fn expr(&mut self, e: &Expr) -> CR<()> {
        match e {
            Expr::Int(n, _) => self.push_int(*n),
            Expr::Float(x, _) => {
                let k = self.konst(Const::Float(*x));
                self.emit(Op::Const(k));
            }
            Expr::Str(s, _) => self.push_str(s),
            Expr::Char(c, _) => self.push_str(&c.to_string()), // shortcut: char -> 1-char str
            Expr::Bool(b, _) => {
                self.emit(if *b { Op::True } else { Op::False });
            }
            Expr::Ident(name, span) => self.load_name(name, *span)?,
            Expr::Unary { op, expr, .. } => {
                self.expr(expr)?;
                self.emit(match op {
                    UnOp::Neg => Op::Neg,
                    UnOp::Not => Op::Not,
                });
            }
            Expr::Binary { op, lhs, rhs, .. } => self.binary(*op, lhs, rhs)?,
            Expr::Call { callee, args, .. } => self.call(callee, args)?,
            Expr::Field { base, name, .. } => {
                self.expr(base)?;
                let k = self.konst(Const::Str(name.clone()));
                self.emit(Op::GetField(k));
            }
            Expr::Index { base, index, .. } => {
                self.expr(base)?;
                self.expr(index)?;
                self.emit(Op::Index);
            }
            Expr::Assign {
                target,
                value,
                span,
            } => {
                // index-assign: base[index] = value  (lists and maps)
                if let Expr::Index { base, index, .. } = target.as_ref() {
                    self.expr(base)?;
                    self.expr(index)?;
                    self.expr(value)?;
                    self.emit(Op::SetIndex);
                    return Ok(());
                }
                let name = match target.as_ref() {
                    Expr::Ident(n, _) => n.clone(),
                    _ => return err(*span, "can only assign to a variable or index in v0.1"),
                };
                self.expr(value)?;
                let fi = self.frames.len() - 1;
                if let Some(slot) = self.find_local(fi, &name) {
                    self.emit(Op::StoreLocal(slot));
                } else {
                    return err(*span, format!("cannot assign to `{name}`"));
                }
                self.emit(Op::Unit);
            }
            Expr::If {
                cond, then, els, ..
            } => {
                self.expr(cond)?;
                let jf = self.emit(Op::JumpIfFalse(0));
                self.block_value(then)?;
                let je = self.emit(Op::Jump(0));
                let else_start = self.here();
                self.patch(jf, else_start);
                match els {
                    Some(e) => self.expr(e)?,
                    None => {
                        self.emit(Op::Unit);
                    }
                }
                let end = self.here();
                self.patch(je, end);
            }
            Expr::Block(b) => self.block_value(b)?,
            Expr::List { items, .. } => {
                for it in items {
                    self.expr(it)?;
                }
                self.emit(Op::MakeList(items.len() as u16));
            }
            Expr::Tuple { items, .. } => {
                // shortcut: tuples are lists in v0.1
                for it in items {
                    self.expr(it)?;
                }
                self.emit(Op::MakeList(items.len() as u16));
            }
            Expr::Map { entries, .. } => {
                for (k, v) in entries {
                    self.expr(k)?;
                    self.expr(v)?;
                }
                self.emit(Op::MakeMap(entries.len() as u16));
            }
            Expr::StructLit { name, fields, .. } => {
                for (k, v) in fields {
                    self.push_str(k);
                    self.expr(v)?;
                }
                let nk = self.konst(Const::Str(name.clone()));
                self.emit(Op::MakeStruct(nk, fields.len() as u16));
            }
            Expr::Closure { params, body, .. } => self.closure(params, body)?,
            Expr::Match {
                scrutinee,
                arms,
                span,
            } => self.match_expr(scrutinee, arms, *span)?,
            Expr::Try { expr, .. } => self.try_expr(expr)?,
        }
        Ok(())
    }

    /// Does `name` resolve to a value (local, captured upvalue, or top-level
    /// function)? Such names shadow natives and variant constructors.
    fn is_value_name(&mut self, name: &str) -> bool {
        let fi = self.frames.len() - 1;
        self.find_local(fi, name).is_some()
            || self.fns.contains_key(name)
            || self.resolve_upval(fi, name).is_some()
    }

    fn load_name(&mut self, name: &str, span: Span) -> CR<()> {
        let fi = self.frames.len() - 1;
        if let Some(slot) = self.find_local(fi, name) {
            self.emit(Op::LoadLocal(slot));
            return Ok(());
        }
        if let Some(u) = self.resolve_upval(fi, name) {
            self.emit(Op::LoadUpval(u));
            return Ok(());
        }
        if let Some(&idx) = self.fns.get(name) {
            self.emit(Op::LoadFunc(idx));
            return Ok(());
        }
        if let Some(info) = self.variants.get(name).cloned() {
            if info.arity != 0 {
                return err(span, format!("`{name}` needs {} argument(s)", info.arity));
            }
            let nk = self.konst(Const::Str(format!("{}::{}", info.enum_name, name)));
            self.emit(Op::MakeEnum(nk, info.tag, 0));
            return Ok(());
        }
        if self.is_native(name) {
            return err(
                span,
                format!("`{name}` is a capability; call it, don't use it as a value"),
            );
        }
        let mut msg = format!("undefined name `{name}`");
        if let Some(s) = self.suggest(name) {
            msg.push_str(&format!("\nhelp: did you mean `{s}`?"));
        }
        err(span, msg)
    }

    /// The nearest known name to an undefined one, for a `did you mean` hint.
    /// Considers locals/upvals in scope, functions, enum variants and natives;
    /// returns one only within edit distance 2 (and shorter than the typo, so a
    /// 1-char name doesn't match everything). Ties break lexicographically so
    /// the suggestion is deterministic despite HashMap order.
    fn suggest(&self, name: &str) -> Option<String> {
        let fi = self.frames.len() - 1;
        let mut cands: Vec<&str> = Vec::new();
        for scope in &self.frames[fi].scopes {
            cands.extend(scope.keys().map(String::as_str));
        }
        cands.extend(self.frames[fi].upval_map.keys().map(String::as_str));
        cands.extend(self.fns.keys().map(String::as_str));
        cands.extend(self.variants.keys().map(String::as_str));
        cands.extend(NATIVE_NAMES.iter().copied());
        cands
            .into_iter()
            .map(|c| (lev(name, c), c))
            .filter(|&(d, _)| d > 0 && d <= 2 && d < name.len())
            .min_by_key(|&(d, c)| (d, c))
            .map(|(_, c)| c.to_string())
    }

    fn binary(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr) -> CR<()> {
        match op {
            BinOp::And => {
                self.expr(lhs)?;
                let jf = self.emit(Op::JumpIfFalse(0));
                self.expr(rhs)?;
                let je = self.emit(Op::Jump(0));
                let false_at = self.here();
                self.patch(jf, false_at);
                self.emit(Op::False);
                let end = self.here();
                self.patch(je, end);
            }
            BinOp::Or => {
                self.expr(lhs)?;
                let jf = self.emit(Op::JumpIfFalse(0));
                self.emit(Op::True);
                let je = self.emit(Op::Jump(0));
                let rhs_at = self.here();
                self.patch(jf, rhs_at);
                self.expr(rhs)?;
                let end = self.here();
                self.patch(je, end);
            }
            BinOp::Coalesce => {
                // a ?? b : if a is Some/Ok unwrap payload[0] else b
                self.expr(lhs)?;
                let t = self.fresh();
                self.emit(Op::StoreLocal(t));
                // success if the variant is Some OR Ok
                self.emit(Op::LoadLocal(t));
                let somek = self.konst(Const::Str("Some".into()));
                self.emit(Op::GetVariantName(somek));
                let jf_some = self.emit(Op::JumpIfFalse(0)); // not Some → check Ok
                let unwrap_from_some = self.emit(Op::Jump(0));
                let check_ok = self.here();
                self.patch(jf_some, check_ok);
                self.emit(Op::LoadLocal(t));
                let okk = self.konst(Const::Str("Ok".into()));
                self.emit(Op::GetVariantName(okk));
                let jf_ok = self.emit(Op::JumpIfFalse(0)); // not Ok → else
                let unwrap_at = self.here();
                self.patch(unwrap_from_some, unwrap_at);
                self.emit(Op::LoadLocal(t));
                self.emit(Op::GetPayload(0));
                let je = self.emit(Op::Jump(0));
                let else_at = self.here();
                self.patch(jf_ok, else_at);
                self.expr(rhs)?;
                let end = self.here();
                self.patch(je, end);
            }
            _ => {
                self.expr(lhs)?;
                self.expr(rhs)?;
                self.emit(match op {
                    BinOp::Add => Op::Add,
                    BinOp::Sub => Op::Sub,
                    BinOp::Mul => Op::Mul,
                    BinOp::Div => Op::Div,
                    BinOp::Mod => Op::Mod,
                    BinOp::Eq => Op::Eq,
                    BinOp::Ne => Op::Ne,
                    BinOp::Lt => Op::Lt,
                    BinOp::Le => Op::Le,
                    BinOp::Gt => Op::Gt,
                    BinOp::Ge => Op::Ge,
                    BinOp::And | BinOp::Or | BinOp::Coalesce => unreachable!(),
                });
            }
        }
        Ok(())
    }

    fn call(&mut self, callee: &Expr, args: &[vela_ast::Arg]) -> CR<()> {
        if let Expr::Ident(name, span) = callee {
            // A user-defined value (local / upvalue / top-level fn) shadows a
            // native or variant of the same name.
            if self.is_value_name(name) {
                self.load_name(name, *span)?;
                for a in args {
                    self.expr(&a.value)?;
                }
                self.emit(Op::Call(args.len() as u16));
                return Ok(());
            }
            // native?
            if self.is_native(name) {
                for a in args {
                    self.expr(&a.value)?;
                }
                let nk = self.konst(Const::Str(name.clone()));
                self.emit(Op::CallNative(nk, args.len() as u16));
                return Ok(());
            }
            // enum variant constructor?
            if let Some(info) = self.variants.get(name).cloned() {
                if info.arity != args.len() {
                    return err(
                        *span,
                        format!(
                            "`{name}` takes {} argument(s), got {}",
                            info.arity,
                            args.len()
                        ),
                    );
                }
                for a in args {
                    self.expr(&a.value)?;
                }
                let nk = self.konst(Const::Str(format!("{}::{}", info.enum_name, name)));
                self.emit(Op::MakeEnum(nk, info.tag, args.len() as u16));
                return Ok(());
            }
        }
        // general value call
        self.expr(callee)?;
        for a in args {
            self.expr(&a.value)?;
        }
        self.emit(Op::Call(args.len() as u16));
        Ok(())
    }

    fn closure(&mut self, params: &[Param], body: &Expr) -> CR<()> {
        let mut frame = Frame::new("<closure>", params.len() as u16);
        for p in params {
            let slot = frame.next_slot;
            frame.next_slot += 1;
            frame.scopes[0].insert(p.name.clone(), slot);
        }
        self.frames.push(frame);
        self.expr(body)?;
        self.emit(Op::Return);
        let mut frame = self.frames.pop().unwrap();
        frame.func.n_locals = frame.next_slot;
        let fidx = self.prog.funcs.len() as u32;
        let upvals = frame.upvals.clone();
        self.prog.funcs.push(frame.func);
        // emit captures in the (now current) enclosing frame
        for uv in &upvals {
            match uv {
                Upval::ParentLocal(slot) => {
                    self.emit(Op::LoadLocal(*slot));
                }
                Upval::ParentUpval(pu) => {
                    self.emit(Op::LoadUpval(*pu));
                }
            }
        }
        self.emit(Op::MakeClosure(fidx, upvals.len() as u16));
        Ok(())
    }

    fn match_expr(&mut self, scrutinee: &Expr, arms: &[vela_ast::Arm], _span: Span) -> CR<()> {
        self.expr(scrutinee)?;
        let s = self.fresh();
        self.emit(Op::StoreLocal(s));
        let mut end_jumps = Vec::new();
        for arm in arms {
            // test, with a scope for bindings
            self.scope_enter();
            let next = self.pattern_test(&arm.pat, s)?;
            self.expr(&arm.body)?;
            let je = self.emit(Op::Jump(0));
            end_jumps.push(je);
            // land failed tests here
            let after = self.here();
            for n in next {
                self.patch(n, after);
            }
            self.scope_exit();
        }
        // no arm matched -> Unit (M1 shortcut: non-exhaustive match)
        self.emit(Op::Unit);
        let end = self.here();
        for je in end_jumps {
            self.patch(je, end);
        }
        Ok(())
    }

    /// Emit a test for `pat` against local slot `s`. Returns the indices of
    /// JumpIfFalse ops that must be patched to the "next arm" label.
    fn pattern_test(&mut self, pat: &Pattern, s: u16) -> CR<Vec<usize>> {
        let mut jumps = Vec::new();
        match pat {
            Pattern::Wildcard(_) => {}
            Pattern::Bind(name, _) => {
                self.emit(Op::LoadLocal(s));
                let slot = self.declare(name);
                self.emit(Op::StoreLocal(slot));
            }
            Pattern::Int(n, _) => {
                self.emit(Op::LoadLocal(s));
                self.push_int(*n);
                self.emit(Op::Eq);
                jumps.push(self.emit(Op::JumpIfFalse(0)));
            }
            Pattern::Str(st, _) => {
                self.emit(Op::LoadLocal(s));
                self.push_str(st);
                self.emit(Op::Eq);
                jumps.push(self.emit(Op::JumpIfFalse(0)));
            }
            Pattern::Bool(b, _) => {
                self.emit(Op::LoadLocal(s));
                self.emit(if *b { Op::True } else { Op::False });
                self.emit(Op::Eq);
                jumps.push(self.emit(Op::JumpIfFalse(0)));
            }
            Pattern::Variant {
                name,
                bindings,
                span,
            } => {
                self.emit(Op::LoadLocal(s));
                let nk = self.konst(Const::Str(name.clone()));
                self.emit(Op::GetVariantName(nk));
                jumps.push(self.emit(Op::JumpIfFalse(0)));
                for (i, b) in bindings.iter().enumerate() {
                    match b {
                        Pattern::Bind(bn, _) => {
                            self.emit(Op::LoadLocal(s));
                            self.emit(Op::GetPayload(i as u16));
                            let slot = self.declare(bn);
                            self.emit(Op::StoreLocal(slot));
                        }
                        Pattern::Wildcard(_) => {}
                        _ => {
                            return err(
                                *span,
                                "nested literal patterns in a variant are not in v0.1 yet",
                            )
                        }
                    }
                }
            }
        }
        Ok(jumps)
    }

    fn try_expr(&mut self, e: &Expr) -> CR<()> {
        // t = e; if t is Err or None -> return t; else unwrap payload[0]
        self.expr(e)?;
        let t = self.fresh();
        self.emit(Op::StoreLocal(t));

        self.emit(Op::LoadLocal(t));
        let errk = self.konst(Const::Str("Err".into()));
        self.emit(Op::GetVariantName(errk));
        let j1 = self.emit(Op::JumpIfFalse(0));
        self.emit(Op::LoadLocal(t));
        self.emit(Op::Return);
        let a1 = self.here();
        self.patch(j1, a1);

        self.emit(Op::LoadLocal(t));
        let nonek = self.konst(Const::Str("None".into()));
        self.emit(Op::GetVariantName(nonek));
        let j2 = self.emit(Op::JumpIfFalse(0));
        self.emit(Op::LoadLocal(t));
        self.emit(Op::Return);
        let a2 = self.here();
        self.patch(j2, a2);

        self.emit(Op::LoadLocal(t));
        self.emit(Op::GetPayload(0));
        Ok(())
    }
}

fn placeholder(name: &str) -> Func {
    Func {
        name: name.to_string(),
        arity: 0,
        n_locals: 0,
        code: Vec::new(),
        consts: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parse + compile; return the CompileError message (panics if it compiled,
    /// so a silently-accepted bad program fails the test too).
    fn compile_err(src: &str) -> String {
        let ast = vela_parser::parse(src).expect("source should parse");
        match compile(&ast) {
            Ok(_) => panic!("expected a compile error, but it compiled"),
            Err(e) => e.msg,
        }
    }

    #[test]
    fn enum_variant_called_with_wrong_arity_is_a_clean_error() {
        // `A` takes 1; calling it with 2 must be a CompileError, not a panic.
        let msg = compile_err("enum E { A(Int) }\nfn main() { A(1, 2) }");
        assert!(
            msg.contains("takes 1 argument(s), got 2"),
            "arity mismatch message, got: {msg:?}"
        );
        // and the zero-arg-vs-args direction
        let msg2 = compile_err("enum E { B }\nfn main() { B(1) }");
        assert!(
            msg2.contains("takes 0 argument(s), got 1"),
            "0-arity call-with-arg message, got: {msg2:?}"
        );
    }

    #[test]
    fn undefined_name_suggests_the_nearest() {
        // A typo of a known name errors cleanly and offers a `did you mean`.
        let msg = compile_err("fn greeting() { 1 }\nfn main() { greetin }");
        assert!(msg.contains("undefined name `greetin`"), "got: {msg:?}");
        assert!(msg.contains("did you mean `greeting`"), "got: {msg:?}");
    }
}
