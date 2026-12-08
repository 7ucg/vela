//! Spike A (ADR 0002) — VM value representation + reference-counting cost.
//!
//! Questions this answers with numbers on Baron's machine:
//!   1. Do scalar ops stay off the heap (no RC traffic)?           → scalar baseline
//!   2. How expensive is an RC clone/drop (the interpreter hot op)? → rc_clone_drop
//!   3. How much does single-threaded `Rc` beat atomic `Arc`?       → the ADR 0002 bet
//!   4. Does a realistic UI-ish object graph stay cheap under RC?   → ui_graph
//!
//! Indicative micro-bench (timed loops + black_box), not criterion-rigorous.
//! Run with: cargo run --release --bin spike_a_values

use std::cell::RefCell;
use std::collections::HashMap;
use std::hint::black_box;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

/// The VM value: inline scalars, or an RC handle to a heap object (ADR 0002).
#[derive(Clone)]
enum Value {
    Int(i64),
    #[allow(dead_code)]
    Str(Rc<String>),
    #[allow(dead_code)]
    List(Rc<RefCell<Vec<Value>>>),
    #[allow(dead_code)]
    Map(Rc<RefCell<HashMap<String, Value>>>),
}

fn bench(name: &str, ops: u64, f: impl FnOnce()) {
    let t = Instant::now();
    f();
    let ns = t.elapsed().as_nanos() as f64;
    println!(
        "{:<22} {:>10} ops   {:>8.2} ns/op   ({:.1} ms total)",
        name,
        ops,
        ns / ops as f64,
        ns / 1e6
    );
}

fn main() {
    println!("Spike A — value representation + RC cost\n");

    // 1. Scalar arithmetic: Value::Int only, must never touch the heap.
    let n = 50_000_000u64;
    bench("scalar_arith", n, || {
        let mut acc = Value::Int(0);
        for i in 0..n {
            if let Value::Int(a) = acc {
                acc = Value::Int(black_box(a.wrapping_add(i as i64)));
            }
        }
        black_box(acc);
    });

    // 2. RC clone+drop: the cost the interpreter pays moving heap values around.
    let n = 50_000_000u64;
    let s: Rc<String> = Rc::new("hello".to_string());
    bench("rc_clone_drop", n, || {
        for _ in 0..n {
            let c = black_box(Rc::clone(&s)); // incr
            black_box(&c);
        } // drop → decr
    });

    // 3. Arc clone+drop: same, but atomic. The ADR 0002 bet is that Rc wins.
    let n = 50_000_000u64;
    let a: Arc<String> = Arc::new("hello".to_string());
    bench("arc_clone_drop", n, || {
        for _ in 0..n {
            let c = black_box(Arc::clone(&a));
            black_box(&c);
        }
    });

    // 4. List build + sum: RC handle + element moves (typical list op).
    let iters = 2_000u64;
    let len = 1_000u64;
    bench("list_build_sum", iters * len, || {
        for _ in 0..iters {
            let list = Rc::new(RefCell::new(Vec::<Value>::with_capacity(len as usize)));
            {
                let mut v = list.borrow_mut();
                for i in 0..len {
                    v.push(Value::Int(i as i64));
                }
            }
            let mut sum = 0i64;
            for val in list.borrow().iter() {
                if let Value::Int(x) = val {
                    sum += *x;
                }
            }
            black_box(sum);
        }
    });

    // 5. UI-ish object graph: build a retained tree of Rc nodes, then
    //    "reconcile" by cloning every node handle (what a diff pass touches).
    #[derive(Clone)]
    struct Node {
        #[allow(dead_code)]
        tag: Rc<String>,
        children: Vec<Rc<Node>>,
    }
    fn build(depth: u32, branch: u32, tag: &Rc<String>) -> Rc<Node> {
        let children = if depth == 0 {
            vec![]
        } else {
            (0..branch).map(|_| build(depth - 1, branch, tag)).collect()
        };
        Rc::new(Node {
            tag: tag.clone(),
            children,
        })
    }
    fn reconcile(n: &Rc<Node>, out: &mut u64) {
        *out += 1;
        let _handle = Rc::clone(n); // incr/decr per node, like a diff
        for c in &n.children {
            reconcile(c, out);
        }
    }
    let tag = Rc::new("div".to_string());
    let tree = build(12, 2, &tag); // 2^13-1 = 8191 nodes
    let passes = 2_000u64;
    let mut node_count = 0u64;
    let t = Instant::now();
    for _ in 0..passes {
        node_count = 0;
        reconcile(&tree, &mut node_count);
        black_box(node_count);
    }
    let total_ops = passes * node_count;
    let ns = t.elapsed().as_nanos() as f64;
    println!(
        "{:<22} {:>10} ops   {:>8.2} ns/node ({} nodes x {} passes, {:.1} ms)",
        "ui_graph_reconcile",
        total_ops,
        ns / total_ops as f64,
        node_count,
        passes,
        ns / 1e6
    );

    println!("\nValue size: {} bytes", std::mem::size_of::<Value>());
}
