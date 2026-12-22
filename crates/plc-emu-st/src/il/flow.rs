use std::collections::HashMap;

use crate::il::{Instruction, Op, When};

/// The instructions of a body, and what can be said of each before it runs. The end is one more.
pub(super) struct Flow {
    pub(super) code: Vec<Instruction>,
    /// Where the jumps lead, those that can run.
    pub(super) targets: HashMap<usize, usize>,
    /// Whether an instruction runs at all.
    pub(super) reached: Vec<bool>,
    /// Whether the current result is still needed before an instruction.
    pub(super) live: Vec<bool>,
}

pub(super) fn reached(code: &[Instruction], targets: &HashMap<usize, usize>) -> Vec<bool> {
    let mut reached = vec![false; code.len() + 1];
    let mut ahead = vec![0];
    while let Some(at) = ahead.pop() {
        if std::mem::replace(&mut reached[at], true) || at == code.len() {
            continue;
        }
        ahead.extend(targets.get(&at));
        if !code[at].op.leaves() {
            ahead.push(at + 1);
        }
    }
    reached
}

pub(super) fn live(code: &[Instruction], targets: &HashMap<usize, usize>) -> Vec<bool> {
    let mut live = vec![false; code.len() + 1];
    loop {
        let mut changed = false;
        for at in (0..code.len()).rev() {
            let needed = match &code[at].op {
                Op::Load { .. } | Op::Formal(..) | Op::Return(When::Always) => false,
                Op::Jump(When::Always, _) => targets.get(&at).is_some_and(|to| live[*to]),
                Op::Call(When::Always, ..) => live[at + 1],
                _ => true,
            };
            changed |= needed != live[at];
            live[at] = needed;
        }
        if !changed {
            return live;
        }
    }
}
