//! Edits, undo and redo on a document with history, against a model of plain pixel
//! arrays: every state the history holds composites as the model says.

#![no_main]

#[path = "../../crates/sumi-image/tests/support/model.rs"]
mod model;

use libfuzzer_sys::fuzz_target;
use model::{Run, edit_from};

fuzz_target!(|data: &[u8]| {
    let mut run = Run::new();
    if data.first().is_some_and(|b| b & 1 == 1) {
        run.history.set_budget(4 * 16384);
    }
    for op in data.chunks_exact(17) {
        let n = |i: usize| u32::from_le_bytes([op[i], op[i + 1], op[i + 2], op[i + 3]]);
        let edit = edit_from(op[0], n(1), n(5), n(9), n(13), run.layers());
        run.apply(&edit);
    }
    run.check(3);
});
