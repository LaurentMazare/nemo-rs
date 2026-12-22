use crate::{Error, Result};
use std::path::Path;

mod chains;
mod reader;

#[derive(Clone, Copy)]
struct Edge {
    mask: u16,
    input: u8,
    output: u8,
    cost: f32,
    dest: u32,
}
struct State {
    start: usize,
    end: usize,
    final_cost: f32,
    // One-based index into ranges, or zero for a sparse state.
    index: u32,
}
// Keep the common forced transitions in the state itself, so following
// one does not require fetching a second cache line from the arc array.
enum Action {
    Epsilon(Edge, u32),
    Forward { next: u32, tail: u32 },
    Branch(State),
}
#[derive(Default)]
struct Layer {
    ids: Vec<usize>,
    // One-based history ids let zero-filled memory represent unvisited states.
    best: Vec<(f32, u32)>,
}

fn next_history_id(len: usize) -> Result<u32> {
    if len >= u32::MAX as usize {
        return Err(Error::HistoryOverflow);
    }
    Ok(len as u32 + 1)
}

impl Layer {
    fn clear(&mut self) {
        for i in self.ids.drain(..) {
            self.best[i].1 = 0;
        }
    }
    // Keep error propagation inline on the per-transition hot path.
    #[inline(always)]
    fn relax(
        &mut self,
        e: Edge,
        output: u32,
        (cost, parent): (f32, u32),
        nodes: &mut Vec<(u32, u32, u32)>,
    ) -> Result<()> {
        let new = cost + e.cost;
        let entry = &mut self.best[e.dest as usize];
        let old = if entry.1 == 0 { f32::INFINITY } else { entry.0 };
        if new < old {
            self.ids.push(e.dest as usize);
            let id = if output == 0 {
                parent
            } else {
                let id = next_history_id(nodes.len())?;
                nodes.push((parent, output, nodes[parent as usize - 1].2 + 1));
                id
            };
            *entry = (new, id);
        }
        Ok(())
    }
}

pub(crate) struct Machine<'a> {
    g: &'a Fst,
    cur: Layer,
    next: Layer,
    nodes: Vec<(u32, u32, u32)>,
    sent: u32,
    threshold: usize,
}
/// Immutable tropical-weight transducer using UTF-8 byte labels and zero for epsilon.
pub struct Fst {
    states: Vec<Action>,
    edges: Vec<Edge>,
    start: usize,
    ranges: Vec<[u16; 257]>,
    // Labels 1..=255 are bytes. Larger labels index reversed output strings.
    strings: Vec<Box<[u8]>>,
    masks: Vec<[u64; 4]>,
}
impl Fst {
    /// Load a trusted OpenFst vector file. Input epsilon cycles must have nonnegative cost.
    pub fn read(file: impl AsRef<Path>) -> Result<Self> {
        let path = file.as_ref();
        std::fs::read(path)
            .and_then(|bytes| reader::decode(&bytes))
            .map_err(|source| Error::LoadFst {
                path: path.to_owned(),
                source: Box::new(source),
            })
    }

    fn new(mut states: Vec<State>, mut edges: Vec<Edge>, start: usize) -> Self {
        // Compute FIRST sets through input-epsilon arcs, including cycles.
        // Bit zero represents acceptance without consuming another byte.
        let mut reachable = vec![[0u64; 4]; states.len()];
        let mut heads = vec![usize::MAX; states.len()];
        let mut links = Vec::new();
        let mut pending = Vec::new();
        let mut queued = vec![false; states.len()];
        for (s, state) in states.iter().enumerate() {
            reachable[s][0] = state.final_cost.is_finite() as u64;
            for e in &edges[state.start..state.end] {
                if e.input == 0 {
                    let head = &mut heads[e.dest as usize];
                    links.push((s, *head));
                    *head = links.len() - 1;
                } else {
                    reachable[s][e.input as usize / 64] |= 1u64 << (e.input % 64);
                }
            }
        }
        for (s, &head) in heads.iter().enumerate() {
            if head != usize::MAX && reachable[s] != [0; 4] {
                pending.push(s);
                queued[s] = true;
            }
        }
        while let Some(s) = pending.pop() {
            queued[s] = false;
            let mut j = heads[s];
            while j != usize::MAX {
                let (parent, next) = links[j];
                let prev = reachable[parent];
                let bits = reachable[s];
                for (word, more) in reachable[parent].iter_mut().zip(bits) {
                    *word |= more;
                }
                if prev != reachable[parent] && !queued[parent] {
                    pending.push(parent);
                    queued[parent] = true;
                }
                j = next;
            }
        }
        drop((heads, links, queued, pending));

        // Many epsilon destinations share the same mask. Store its index
        // in the spare two bytes of each arc. Mask zero disables pruning
        // if a graph has more distinct masks than fit in the index.
        let mut masks = vec![[u64::MAX; 4]];
        let mut ids = std::collections::HashMap::new();
        for e in &mut edges {
            if e.input == 0 {
                let bits = reachable[e.dest as usize];
                e.mask = *ids.entry(bits).or_insert_with(|| {
                    if let Ok(i) = u16::try_from(masks.len()) {
                        masks.push(bits);
                        i
                    } else {
                        0
                    }
                });
            }
        }
        drop((reachable, ids));

        // Use direct byte lookup for high fan-out states. Adjacent offsets
        // delimit a stable slice including all equal-label alternatives.
        let mut ranges = vec![];
        for state in &mut states {
            let arcs = &edges[state.start..state.end];
            if arcs.len() <= u16::MAX as usize
                && arcs.len() - arcs.partition_point(|e| e.input == 0) > 32
            {
                let mut table = [0u16; 257];
                let mut j = 0;
                for (i, t) in table.iter_mut().enumerate() {
                    while j < arcs.len() && (arcs[j].input as usize) < i {
                        j += 1;
                    }
                    *t = j as u16;
                }
                ranges.push(table);
                state.index = ranges.len() as u32;
            }
        }
        let (states, strings) = chains::compile(states, &mut edges, start);
        Self {
            strings,
            ranges,
            states,
            edges,
            start,
            masks,
        }
    }
    #[inline(always)]
    fn matching<'a>(&'a self, st: &State, arcs: &'a [Edge], byte: u8) -> &'a [Edge] {
        if st.index != 0 {
            let t = &self.ranges[st.index as usize - 1];
            let i = byte as usize;
            return &self.edges[st.start + t[i] as usize..st.start + t[i + 1] as usize];
        }
        let start = if arcs.len() > 12 {
            arcs.partition_point(|e| e.input < byte)
        } else {
            arcs.iter()
                .position(|e| e.input >= byte)
                .unwrap_or(arcs.len())
        };
        let tail = &arcs[start..];
        let count = tail.iter().take_while(|e| e.input == byte).count();
        &tail[..count]
    }
    /// Return the lowest-cost rewrite, or None if no path accepts the input.
    pub fn rewrite(&self, text: &str) -> Result<Option<String>> {
        self.machine().rewrite(text)
    }
    pub(crate) fn machine(&self) -> Machine<'_> {
        let layer = || Layer {
            ids: vec![],
            best: vec![(0., 0); self.states.len()],
        };
        let mut m = Machine {
            g: self,
            cur: layer(),
            next: layer(),
            nodes: vec![],
            sent: 0,
            threshold: 32768,
        };
        m.reset(self.start, 0.);
        m
    }
}
impl Machine<'_> {
    fn reset(&mut self, state: usize, cost: f32) {
        self.cur.clear();
        self.next.clear();
        self.nodes.clear();
        self.sent = 1;
        self.cur.ids.push(state);
        self.cur.best[state] = (cost, 1);
        self.nodes.push((0, 0, 0));
    }
    pub(crate) fn rewrite(&mut self, text: &str) -> Result<Option<String>> {
        if text.contains('\0') {
            return Err(Error::NulInput);
        }
        let mut out = Vec::with_capacity(text.len());
        let mut state = self.g.start;
        let mut cost = 0.;
        // A verbalizer often has only one path through the token wrapper.
        // Emit directly until the first choice, retaining the exact path cost.
        let mut remaining = text.as_bytes();
        while let Some((&b, tail)) = remaining.split_first() {
            let Action::Branch(st) = &self.g.states[state] else {
                break;
            };
            let arcs = &self.g.edges[st.start..st.end];
            if arcs.first().is_some_and(|e| e.input == 0) {
                break;
            }
            let [e] = self.g.matching(st, arcs, b) else {
                break;
            };
            cost += e.cost;
            if cost == f32::INFINITY {
                return Ok(None);
            }
            if e.output != 0 {
                out.push(e.output);
            }
            state = e.dest as usize;
            remaining = tail;
        }
        self.reset(state, cost);
        for b in remaining.iter().copied().chain([0]) {
            if !self.step(b, &mut out)? {
                return Ok(None);
            }
        }
        Ok(Some(String::from_utf8(out)?))
    }
    // Drop dead branches and the already emitted prefix. Re-index live paths
    // in creation order so every parent has been translated before its children.
    fn compact(&mut self) {
        let mut map = vec![0u32; self.nodes.len() + 1];
        for &s in &self.cur.ids {
            let mut id = self.cur.best[s].1;
            while id != self.sent && map[id as usize] == 0 {
                map[id as usize] = 1;
                id = self.nodes[id as usize - 1].0;
            }
        }
        let mut len = 1usize;
        map[self.sent as usize] = 1;
        self.nodes[0] = (0, 0, 0);
        for i in 1..map.len() {
            if map[i] == 0 || i == self.sent as usize {
                continue;
            }
            let (prev, c, _) = self.nodes[i - 1];
            let p = map[prev as usize];
            let depth = self.nodes[p as usize - 1].2 + 1;
            self.nodes[len] = (p, c, depth);
            len += 1;
            map[i] = len as u32;
        }
        // Repeated visits to a state are possible after a cheaper path is found.
        let mut seen = std::collections::HashSet::new();
        for &s in &self.cur.ids {
            if seen.insert(s) {
                self.cur.best[s].1 = map[self.cur.best[s].1 as usize];
            }
        }
        self.nodes.truncate(len);
        self.sent = 1;
        self.threshold = 32768.max(len * 2);
    }
    // Requeue improved epsilon paths. Zero as input signals end of stream.
    pub(crate) fn step(&mut self, byte: u8, out: &mut Vec<u8>) -> Result<bool> {
        if self.nodes.len() > self.threshold {
            self.compact();
        }
        let b = byte;
        let word = b as usize / 64;
        let bit = 1u64 << (b % 64);
        let g = self.g;
        let sent = self.sent;
        let (cur, next, nodes) = (&mut self.cur, &mut self.next, &mut self.nodes);
        let mut best = (f32::INFINITY, 0);
        let mut i = 0;
        while i < cur.ids.len() {
            let s = cur.ids[i];
            i += 1;
            let h = cur.best[s];
            let st = match &g.states[s] {
                Action::Forward { next, tail } => {
                    // With other paths queued, preserve breadth-first tie order.
                    // Otherwise no other path can enter this private chain.
                    let d = if i == cur.ids.len() { tail } else { next };
                    let entry = &mut cur.best[*d as usize];
                    if entry.1 == 0 || h.0 < entry.0 {
                        *entry = h;
                        cur.ids.push(*d as usize);
                    }
                    continue;
                }
                Action::Epsilon(e, label) => {
                    if g.masks[e.mask as usize][word] & bit != 0 {
                        cur.relax(*e, *label, h, nodes)?;
                    }
                    continue;
                }
                Action::Branch(st) => st,
            };
            let arcs = &g.edges[st.start..st.end];
            let mut j = 0;
            while j < arcs.len() && arcs[j].input == 0 {
                if g.masks[arcs[j].mask as usize][word] & bit != 0 {
                    cur.relax(arcs[j], arcs[j].output as u32, h, nodes)?;
                }
                j += 1;
            }
            if b == 0 {
                let cost = h.0 + st.final_cost;
                if cost < best.0 {
                    best = (cost, h.1);
                }
            } else {
                for &e in g.matching(st, &arcs[j..], b) {
                    next.relax(e, e.output as u32, h, nodes)?;
                }
            }
        }

        // Before the next input byte every path descends from one of these histories.
        let shared = if b == 0 {
            if !best.0.is_finite() {
                return Ok(false);
            }
            best.1
        } else {
            if next.ids.is_empty() {
                return Ok(false);
            }
            let depth = |id: u32| nodes[id as usize - 1].2;
            let mut common = next.best[next.ids[0]].1;
            for &s in &next.ids[1..] {
                if common == sent {
                    break;
                }
                let mut other = next.best[s].1;
                while common != other {
                    let d = depth(common);
                    let e = depth(other);
                    if d >= e {
                        common = nodes[common as usize - 1].0;
                    }
                    if e >= d {
                        other = nodes[other as usize - 1].0;
                    }
                }
            }
            common
        };

        let start = out.len();
        let mut id = shared;
        while id != sent {
            let (p, c, _) = nodes[id as usize - 1];
            if c <= 255 {
                out.push(c as u8);
            } else {
                out.extend_from_slice(&g.strings[(c - 256) as usize]);
            }
            id = p;
        }
        out[start..].reverse();
        self.sent = shared;
        cur.clear();
        std::mem::swap(cur, next);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_id_limit() -> Result<()> {
        let limit = u32::MAX as usize;
        assert_eq!(next_history_id(limit - 1)?, u32::MAX);
        assert!(matches!(
            next_history_id(limit),
            Err(Error::HistoryOverflow)
        ));
        Ok(())
    }

    #[test]
    fn delay_ambiguous_output_and_choose_lowest_final_cost() -> Result<()> {
        // a -> x or y, ab -> yz. The y path loses on "a" alone.
        let graph = Fst::new(
            vec![
                State {
                    index: 0,
                    start: 0,
                    end: 2,
                    final_cost: f32::INFINITY,
                },
                State {
                    index: 0,
                    start: 2,
                    end: 2,
                    final_cost: 0.,
                },
                State {
                    index: 0,
                    start: 2,
                    end: 3,
                    final_cost: 2.,
                },
                State {
                    index: 0,
                    start: 3,
                    end: 4,
                    final_cost: f32::INFINITY,
                },
                State {
                    index: 0,
                    start: 4,
                    end: 4,
                    final_cost: 0.,
                },
            ],
            vec![
                Edge {
                    mask: 0,
                    input: 97,
                    output: 120,
                    cost: 1.,
                    dest: 1,
                },
                Edge {
                    mask: 0,
                    input: 97,
                    output: 121,
                    cost: 0.,
                    dest: 2,
                },
                Edge {
                    mask: 0,
                    input: 98,
                    output: 0,
                    cost: 0.,
                    dest: 3,
                },
                Edge {
                    mask: 0,
                    input: 0,
                    output: 122,
                    cost: -0.1,
                    dest: 4,
                },
            ],
            0,
        );
        assert_eq!(graph.rewrite("a")?.as_deref(), Some("x"));
        assert_eq!(graph.rewrite("ab")?.as_deref(), Some("yz"));
        assert!(graph.rewrite("b")?.is_none());
        let mut m = graph.machine();
        let mut bytes = Vec::new();
        assert!(m.step(b'a', &mut bytes)?);
        assert!(bytes.is_empty());
        m.compact();
        assert!(m.step(b'b', &mut bytes)?);
        assert_eq!(bytes, b"y");
        m.compact();
        assert!(m.step(0, &mut bytes)?);
        assert_eq!(bytes, b"yz");
        Ok(())
    }

    #[test]
    fn epsilon_cycle_before_and_after_a_dense_state() -> Result<()> {
        let state = |start, end, final_cost| State {
            start,
            end,
            final_cost,
            index: 0,
        };
        let epsilon = |dest, output, cost| Edge {
            input: 0,
            output,
            cost,
            dest,
            mask: 0,
        };
        // The cycle costs zero. Only state 1 consumes bytes and only state 2 accepts.
        let mut edges = vec![
            epsilon(1, b'x', -1.),
            epsilon(0, 0, 1.),
            epsilon(2, b'z', 0.),
        ];
        edges.extend((1..=255).map(|input| Edge {
            input,
            output: input,
            cost: 0.,
            dest: 0,
            mask: 0,
        }));
        let g = Fst::new(
            vec![
                state(0, 1, f32::INFINITY),
                state(1, 258, f32::INFINITY),
                state(258, 258, 0.),
            ],
            edges,
            0,
        );
        assert_eq!(g.rewrite("")?.as_deref(), Some("xz"));
        assert_eq!(g.rewrite("aB")?.as_deref(), Some("xaxBxz"));
        Ok(())
    }
}
