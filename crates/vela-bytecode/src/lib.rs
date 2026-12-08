//! Vela bytecode — the instruction set the compiler emits and the VM runs.
//!
//! M1 implementation note (deviation from `docs/language/06-bytecode.md`): the
//! v0.1 VM is **stack-based**, not register-based. A stack machine is far simpler
//! to compile to and get correct; the register design in the spec is the
//! optimization target for a later pass. The `.vlb` container + versioning and
//! the capability model are unchanged. `shortcut: stack VM, switch to register
//! encoding during the M7 perf pass`.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Const {
    Int(i64),
    Float(f64),
    Str(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Op {
    // literals / constants
    Const(u32), // push consts[idx]
    True,
    False,
    Unit,
    Pop,
    // locals (by slot)
    LoadLocal(u16),
    StoreLocal(u16),
    // upvalues (closure captures)
    LoadUpval(u16),
    // references to top-level callables
    LoadFunc(u32), // push Value::Func(idx)
    // unary / binary
    Neg,
    Not,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    // control flow (relative jumps)
    Jump(i32),
    JumpIfFalse(i32),
    // calls
    Call(u16),            // call a Value callee with N args (callee pushed under args)
    CallNative(u32, u16), // native name (const idx) + arg count
    Return,
    // data structures
    MakeList(u16),
    MakeMap(u16), // build a map from N key/value pairs on the stack (k0,v0,...)
    Index,
    SetIndex,                // base[index] = value; pops value, index, base (in that order)
    MakeStruct(u32, u16),    // type-name const idx, field count (values on stack)
    GetField(u32),           // field-name const idx
    MakeEnum(u32, u32, u16), // enum-name const idx, variant tag, payload count
    GetTag,                  // push Int tag of an enum value
    GetVariantName(u32),     // push Bool: does the enum value's variant name == consts[idx]?
    GetPayload(u16),         // push payload[i] of an enum value
    MakeClosure(u32, u16),   // function idx, capture count (captures on stack)
}

/// A compiled function: its own code and constant pool.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Func {
    pub name: String,
    pub arity: u16,
    pub n_locals: u16,
    pub code: Vec<Op>,
    pub consts: Vec<Const>,
}

impl Func {
    pub fn konst(&mut self, c: Const) -> u32 {
        // dedupe simple constants
        if let Some(i) = self.consts.iter().position(|x| x == &c) {
            return i as u32;
        }
        self.consts.push(c);
        (self.consts.len() - 1) as u32
    }
}

/// A whole compiled program.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Program {
    pub funcs: Vec<Func>,
    pub entry: usize, // index of `main`
}

/// `.vlb` container: 4-byte magic + u16 format version + bincode payload.
pub const VLB_MAGIC: &[u8; 4] = b"VELA";
pub const VLB_VERSION: u16 = 1;

impl Program {
    /// Serialize to the `.vlb` container format.
    pub fn to_vlb(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(VLB_MAGIC);
        out.extend_from_slice(&VLB_VERSION.to_le_bytes());
        let payload = bincode::serialize(self).expect("bytecode is always serializable");
        out.extend_from_slice(&payload);
        out
    }

    /// Load from the `.vlb` container format, validating magic + version.
    pub fn from_vlb(bytes: &[u8]) -> Result<Program, String> {
        if bytes.len() < 6 || &bytes[0..4] != VLB_MAGIC {
            return Err("not a .vlb file (bad magic)".into());
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != VLB_VERSION {
            return Err(format!(
                "unsupported .vlb version {version} (this build reads {VLB_VERSION})"
            ));
        }
        bincode::deserialize(&bytes[6..]).map_err(|e| format!("corrupt .vlb: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn specimen() -> Program {
        let main = Func {
            name: "main".into(),
            arity: 0,
            n_locals: 1,
            code: vec![
                Op::Const(0),
                Op::Const(1),
                Op::Add,
                Op::StoreLocal(0),
                Op::LoadLocal(0),
                Op::CallNative(2, 1),
                Op::Return,
            ],
            consts: vec![Const::Int(40), Const::Int(2), Const::Str("print".into())],
        };
        Program {
            funcs: vec![main],
            entry: 0,
        }
    }

    #[test]
    fn vlb_roundtrips_structurally() {
        let p = specimen();
        let bytes = p.to_vlb();
        let back = Program::from_vlb(&bytes).expect("reads back");
        // No PartialEq on Program/Func/Op — Debug captures every field, and a
        // re-serialize must be byte-identical.
        assert_eq!(format!("{p:?}"), format!("{back:?}"));
        assert_eq!(bytes, back.to_vlb());
        assert_eq!(back.entry, 0);
        assert_eq!(back.funcs[0].consts[2], Const::Str("print".into()));
    }

    #[test]
    fn vlb_header_is_validated() {
        // good header, magic + version
        assert_eq!(&specimen().to_vlb()[0..4], VLB_MAGIC);
        // bad magic
        assert!(Program::from_vlb(b"NOPExxxxxx").is_err());
        // too short to hold magic + version
        assert!(Program::from_vlb(b"VEL").is_err());
        // right magic, wrong version
        let mut bad = Vec::from(&VLB_MAGIC[..]);
        bad.extend_from_slice(&(VLB_VERSION + 1).to_le_bytes());
        bad.extend_from_slice(b"payload");
        assert!(Program::from_vlb(&bad).is_err());
    }
}
