use crate::{Error, Result};
use rustfst::prelude::*;
use std::path::Path;
type Graph = VectorFst<TropicalWeight>;
#[derive(Clone, Copy)]
struct Edge {
    input: u32,
    output: u32,
    cost: f32,
    dest: usize,
}
struct State {
    start: usize,
    end: usize,
    final_cost: f32,
}
#[derive(Default)]
struct Layer {
    ids: Vec<usize>,
    best: Vec<(f32, usize)>,
}
impl Layer {
    fn clear(&mut self) {
        for i in self.ids.drain(..) {
            self.best[i].0 = f32::INFINITY;
        }
    }
    fn relax(
        &mut self,
        e: Edge,
        (cost, parent): (f32, usize),
        nodes: &mut Vec<(usize, u32, usize)>,
    ) {
        let new = cost + e.cost;
        let entry = &mut self.best[e.dest];
        if new < entry.0 {
            self.ids.push(e.dest);
            let id = if e.output == 0 {
                parent
            } else {
                nodes.push((
                    parent,
                    e.output,
                    if parent == 0 {
                        1
                    } else {
                        nodes[parent - 1].2 + 1
                    },
                ));
                nodes.len()
            };
            *entry = (new, id);
        }
    }
}

pub(crate) struct Machine<'a> {
    g: &'a Fst,
    cur: Layer,
    next: Layer,
    nodes: Vec<(usize, u32, usize)>,
    sent: usize,
    threshold: usize,
}
/// Immutable tropical-weight transducer using UTF-8 byte labels and zero for epsilon.
pub struct Fst {
    states: Vec<State>,
    edges: Vec<Edge>,
    start: usize,
}
impl Fst {
    /// Load a trusted OpenFst vector file. Input epsilon cycles must have nonnegative cost.
    pub fn read(file: impl AsRef<Path>) -> Result<Self> {
        let path = file.as_ref();
        Self::load(path).map_err(|source| Error::LoadFst {
            path: path.to_owned(),
            source,
        })
    }

    fn load(path: &Path) -> std::result::Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let graph = Graph::read(path)?;
        let mut states = Vec::new();
        let mut edges = Vec::new();
        for s in graph.states_iter() {
            let start = edges.len();
            for a in graph.get_trs(s)?.trs() {
                if a.ilabel > 255 || a.olabel > 255 {
                    return Err("expected byte labels".into());
                }
                if a.nextstate as usize >= graph.num_states() {
                    return Err("invalid transition destination".into());
                }
                edges.push(Edge {
                    input: a.ilabel,
                    output: a.olabel,
                    cost: *a.weight.value(),
                    dest: a.nextstate as usize,
                });
            }
            edges[start..].sort_by_key(|e| e.input);
            states.push(State {
                start,
                end: edges.len(),
                final_cost: graph.final_weight(s)?.map_or(f32::INFINITY, |w| *w.value()),
            });
        }

        let start = graph.start().ok_or("missing initial state")? as usize;
        if start >= states.len() {
            return Err("invalid initial state".into());
        }
        Ok(Self {
            states,
            edges,
            start,
        })
    }
    /// Return the lowest-cost rewrite, or None if no path accepts the input.
    pub fn rewrite(&self, text: &str) -> Result<Option<String>> {
        self.machine().rewrite(text)
    }
    pub(crate) fn machine(&self) -> Machine<'_> {
        let layer = || Layer {
            ids: vec![],
            best: vec![(f32::INFINITY, 0); self.states.len()],
        };
        let mut m = Machine {
            g: self,
            cur: layer(),
            next: layer(),
            nodes: vec![],
            sent: 0,
            threshold: 32768,
        };
        m.reset();
        m
    }
}
impl Machine<'_> {
    fn reset(&mut self) {
        self.cur.clear();
        self.next.clear();
        self.nodes.clear();
        self.sent = 0;
        self.cur.ids.push(self.g.start);
        self.cur.best[self.g.start] = (0., 0);
    }
    pub(crate) fn rewrite(&mut self, text: &str) -> Result<Option<String>> {
        if text.contains('\0') {
            return Err(Error::NulInput);
        }
        self.reset();
        let mut out = vec![];
        for b in text.bytes().chain([0]) {
            if !self.step(b, &mut out) {
                return Ok(None);
            }
        }
        Ok(Some(String::from_utf8(out)?))
    }
    // Drop dead branches and the already emitted prefix. Re-index live paths
    // in creation order so every parent has been translated before its children.
    fn compact(&mut self) {
        let mut map = vec![0; self.nodes.len() + 1];
        for &s in &self.cur.ids {
            let mut id = self.cur.best[s].1;
            while id != self.sent && map[id] == 0 {
                map[id] = 1;
                id = self.nodes[id - 1].0;
            }
        }
        let mut len = 0;
        for i in 1..map.len() {
            if map[i] == 0 {
                continue;
            }
            let (prev, c, _) = self.nodes[i - 1];
            let p = map[prev];
            let depth = if p == 0 { 1 } else { self.nodes[p - 1].2 + 1 };
            self.nodes[len] = (p, c, depth);
            len += 1;
            map[i] = len;
        }
        // Repeated visits to a state are possible after a cheaper path is found.
        let mut seen = std::collections::HashSet::new();
        for &s in &self.cur.ids {
            if seen.insert(s) {
                self.cur.best[s].1 = map[self.cur.best[s].1];
            }
        }
        self.nodes.truncate(len);
        self.sent = 0;
        self.threshold = 32768.max(len * 2);
    }
    // Requeue improved epsilon paths. Zero as input signals end of stream.
    pub(crate) fn step(&mut self, byte: u8, out: &mut Vec<u8>) -> bool {
        if self.nodes.len() > self.threshold {
            self.compact();
        }
        let b = u32::from(byte);
        let g = self.g;
        let sent = self.sent;
        let (cur, next, nodes) = (&mut self.cur, &mut self.next, &mut self.nodes);
        let mut best = (f32::INFINITY, 0);
        let mut i = 0;
        while i < cur.ids.len() {
            let s = cur.ids[i];
            i += 1;
            let h = cur.best[s];
            let st = &g.states[s];
            let arcs = &g.edges[st.start..st.end];
            let mut j = 0;
            while j < arcs.len() && arcs[j].input == 0 {
                cur.relax(arcs[j], h, nodes);
                j += 1;
            }
            if b == 0 {
                let cost = h.0 + st.final_cost;
                if cost < best.0 {
                    best = (cost, h.1);
                }
            } else {
                let mut a = &arcs[j..];
                if a.len() > 12 {
                    a = &a[a.partition_point(|e| e.input < b)..];
                }
                for &e in a {
                    if e.input > b {
                        break;
                    }
                    if e.input == b {
                        next.relax(e, h, nodes);
                    }
                }
            }
        }

        // Before the next input byte every path descends from one of these histories.
        let shared = if b == 0 {
            if !best.0.is_finite() {
                return false;
            }
            best.1
        } else {
            if next.ids.is_empty() {
                return false;
            }
            let depth = |id: usize| if id == 0 { 0 } else { nodes[id - 1].2 };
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
                        common = nodes[common - 1].0;
                    }
                    if e >= d {
                        other = nodes[other - 1].0;
                    }
                }
            }
            common
        };

        let start = out.len();
        let mut id = shared;
        while id != sent {
            let (p, c, _) = nodes[id - 1];
            out.push(c as u8);
            id = p;
        }
        out[start..].reverse();
        self.sent = shared;
        cur.clear();
        std::mem::swap(cur, next);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delay_ambiguous_output_and_choose_lowest_final_cost() -> Result<()> {
        // a -> x or y, ab -> yz. The y path loses on "a" alone.
        let graph = Fst {
            start: 0,
            states: vec![
                State {
                    start: 0,
                    end: 2,
                    final_cost: f32::INFINITY,
                },
                State {
                    start: 2,
                    end: 2,
                    final_cost: 0.,
                },
                State {
                    start: 2,
                    end: 3,
                    final_cost: 2.,
                },
                State {
                    start: 3,
                    end: 4,
                    final_cost: f32::INFINITY,
                },
                State {
                    start: 4,
                    end: 4,
                    final_cost: 0.,
                },
            ],
            edges: vec![
                Edge {
                    input: 97,
                    output: 120,
                    cost: 1.,
                    dest: 1,
                },
                Edge {
                    input: 97,
                    output: 121,
                    cost: 0.,
                    dest: 2,
                },
                Edge {
                    input: 98,
                    output: 0,
                    cost: 0.,
                    dest: 3,
                },
                Edge {
                    input: 0,
                    output: 122,
                    cost: -0.1,
                    dest: 4,
                },
            ],
        };
        assert_eq!(graph.rewrite("a")?.as_deref(), Some("x"));
        assert_eq!(graph.rewrite("ab")?.as_deref(), Some("yz"));
        assert!(graph.rewrite("b")?.is_none());
        let mut m = graph.machine();
        let mut bytes = Vec::new();
        assert!(m.step(b'a', &mut bytes));
        assert!(bytes.is_empty());
        m.compact();
        assert!(m.step(b'b', &mut bytes));
        assert_eq!(bytes, b"y");
        m.compact();
        assert!(m.step(0, &mut bytes));
        assert_eq!(bytes, b"yz");
        Ok(())
    }
}
