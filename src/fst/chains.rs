//! Combine output along forced epsilon paths without reordering competing paths.
//! Shortening the paths themselves changes which equal-cost alternative wins.
use super::{Action, Edge, State};

pub(super) fn compile(
    states: Vec<State>,
    edges: &mut Vec<Edge>,
    start: usize,
) -> (Vec<Action>, Vec<Box<[u8]>>) {
    // A chain cannot cross a join or the start state. Either would allow
    // reaching its tail without having produced the entire output prefix.
    let mut incoming = vec![0u8; states.len()];
    incoming[start] = 1;
    for e in edges.iter() {
        let n = &mut incoming[e.dest as usize];
        *n = n.saturating_add(1);
    }
    // Forced arcs live in the state table. Compact the remaining arcs in
    // place, preserving their order and each state's relative byte offsets.
    let mut kept = 0;
    let mut actions: Vec<_> = states
        .into_iter()
        .map(|mut st| {
            if st.start + 1 == st.end && edges[st.start].input == 0 && !st.final_cost.is_finite() {
                let e = edges[st.start];
                Action::Epsilon(e, e.output as u32)
            } else {
                let len = st.end - st.start;
                edges.copy_within(st.start..st.end, kept);
                st.start = kept;
                kept += len;
                st.end = kept;
                Action::Branch(st)
            }
        })
        .collect();
    edges.truncate(kept);
    edges.shrink_to_fit();

    // Only move output across zero-cost arcs. All internal states are
    // non-final and have no other way to consume input or emit a prefix.
    let mut predecessor = vec![None; actions.len()];
    for (i, action) in actions.iter().enumerate() {
        if let Action::Epsilon(e, _) = action {
            let dst = e.dest as usize;
            if incoming[dst] == 1 && e.cost == 0. && matches!(actions[dst], Action::Epsilon(..)) {
                predecessor[dst] = Some(i as u32);
            }
        }
    }

    // Walk backwards from each tail. This also puts the output in the
    // reverse order needed when walking a history from child to parent.
    // Isolated cycles have no tail and are left unchanged.
    let mut strings = Vec::new();
    let mut bytes = Vec::new();
    for tail in 0..actions.len() {
        let Action::Epsilon(last, _) = actions[tail] else {
            continue;
        };
        if predecessor[tail].is_none() || predecessor[last.dest as usize] == Some(tail as u32) {
            continue;
        }
        bytes.clear();
        let mut i = tail;
        while let Action::Epsilon(e, _) = actions[i] {
            if e.output != 0 {
                bytes.push(e.output);
            }
            if i != tail {
                actions[i] = Action::Forward {
                    next: e.dest,
                    tail: tail as u32,
                };
            }
            let Some(prev) = predecessor[i] else { break };
            i = prev as usize;
        }
        // Each multi-byte label takes at least two of the graph's u32
        // states, so its index plus the reserved byte labels fits in u32.
        let label = match bytes.as_slice() {
            [] => 0,
            [byte] => *byte as u32,
            _ => {
                strings.push(bytes.as_slice().into());
                255 + strings.len() as u32
            }
        };
        actions[tail] = Action::Epsilon(last, label);
    }
    (actions, strings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Fst, Result};

    fn graph(rows: &[&[(u8, u8, u32)]]) -> Fst {
        let mut edges = Vec::new();
        let mut states = Vec::new();
        for row in rows {
            let start = edges.len();
            for &(input, output, dest) in *row {
                edges.push(Edge {
                    input,
                    output,
                    dest,
                    cost: 0.,
                    mask: 0,
                });
            }
            states.push(State {
                start,
                end: edges.len(),
                index: 0,
                final_cost: if row.is_empty() { 0. } else { f32::INFINITY },
            });
        }
        Fst::new(states, edges, 0)
    }

    #[test]
    fn shorter_path_wins_a_tie_even_when_listed_second() -> Result<()> {
        // Both alternatives reach state 7. Jumping straight to both tails
        // would give the longer path the first opportunity to enter it.
        let g = graph(&[
            &[(b'a', b'!', 1)],
            &[(b'x', 0, 2), (b'x', 0, 5), (b'y', 0, 2)],
            &[(0, b'a', 3)],
            &[(0, b'b', 4)],
            &[(0, b'c', 7)],
            &[(0, b'd', 6)],
            &[(0, b'e', 7)],
            &[],
        ]);
        assert_eq!(g.strings.len(), 2);
        assert_eq!(g.rewrite("ax")?.as_deref(), Some("!de"));
        assert_eq!(g.rewrite("ay")?.as_deref(), Some("!abc"));
        assert!(g.rewrite("az")?.is_none());
        Ok(())
    }

    #[test]
    fn shared_suffix_emits_only_when_input_commits_it() -> Result<()> {
        // Two entrances into the same chain, including a UTF-8 output and
        // a silent arc. The second entrance must not inherit the first byte.
        let g = graph(&[
            &[(b'a', 0, 1), (b'b', 0, 2)],
            &[(0, b'!', 2)],
            &[(0, 0xc3, 3)],
            &[(0, 0, 4)],
            &[(0, 0xa9, 5)],
            &[(b'c', b'.', 6)],
            &[],
        ]);
        assert_eq!(g.rewrite("ac")?.as_deref(), Some("!é."));
        let mut machine = g.machine();
        let mut out = vec![];
        assert!(machine.step(b'b', &mut out)?);
        assert!(out.is_empty());
        assert!(machine.step(b'c', &mut out)?);
        assert_eq!(out, "é.".as_bytes());
        machine.compact(&mut Vec::new());
        assert!(machine.step(0, &mut out)?);
        assert_eq!(out, "é.".as_bytes());
        Ok(())
    }
}
