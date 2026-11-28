//! Random edit sequences against a model of plain pixel arrays: every state in the
//! history composites as the model says (so undo and redo give back exactly what was
//! there, and no edit changes an earlier snapshot).

#[path = "support/model.rs"]
mod model;

use model::{Run, edit_from};
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn every_state_composites_as_modeled(ops in prop::collection::vec((any::<u8>(), any::<u32>(), any::<u32>(), any::<u32>(), any::<u32>()), 1..40)) {
        let mut run = Run::new();
        for (kind, a, b, c, d) in ops {
            let edit = edit_from(kind, a, b, c, d, run.layers());
            run.apply(&edit);
        }
        run.check(7);
    }
}

#[test]
fn a_long_session_with_a_small_budget() {
    let mut run = Run::new();
    run.history.set_budget(8 * 16384);
    let mut seed = 0x1234_5678_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed as u32
    };
    for _ in 0..300 {
        let edit = edit_from(next() as u8, next(), next(), next(), next(), run.layers());
        run.apply(&edit);
        assert!(run.history.overhead() <= 8 * 16384 || run.history.current_index() == 0);
    }
    run.check(5);
}
