// OpenFst VectorFst<StdArc> as written by Pynini. Decode directly into
// the execution layout without allocating an intermediate graph.
use super::{Edge, Fst, State};
use std::io::{Error, ErrorKind, Result};

fn invalid(msg: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, msg)
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (head, rest) = self
            .0
            .split_at_checked(n)
            .ok_or_else(|| invalid("truncated FST"))?;
        self.0 = rest;
        Ok(head)
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn count(&mut self) -> Result<usize> {
        let n = i64::from_le_bytes(self.take(8)?.try_into().unwrap());
        n.try_into()
            .map_err(|_| invalid("invalid FST count or state"))
    }
    fn string(&mut self) -> Result<&'a [u8]> {
        let n = self.u32()?;
        self.take(n as usize)
    }
    fn symbols(&mut self) -> Result<()> {
        if self.u32()? != 2_125_658_996 {
            return Err(invalid("invalid symbol table"));
        }
        self.string()?;
        self.take(8)?;
        for _ in 0..self.count()? {
            self.string()?;
            self.take(8)?;
        }
        Ok(())
    }
}

pub(super) fn decode(bytes: &[u8]) -> Result<Fst> {
    let mut r = Reader(bytes);
    if r.u32()? != 0x7eb2fdd6
        || r.string()? != b"vector"
        || r.string()? != b"standard"
        || r.u32()? != 2
    {
        return Err(invalid(
            "expected OpenFst vector version 2 with standard arcs",
        ));
    }
    let flags = r.u32()?;
    // The shared OpenFst header can set IS_ALIGNED (0x4), but vector
    // writers still serialize states and arcs sequentially without padding.
    if flags & !7 != 0 {
        return Err(invalid("unsupported FST flags"));
    }
    r.take(8)?; // properties
    let start = r.count()?;
    let n = r.count()?;
    let declared = r.count()?;
    for bit in [1, 2] {
        if flags & bit != 0 {
            r.symbols()?;
        }
    }
    // A state stores a final weight and i64 arc count. Some writers leave
    // the total count at zero, so bound allocations by the actual file size.
    if n > r.0.len() / 12 || start >= n || n > u32::MAX as usize {
        return Err(invalid("invalid state count or start state"));
    }
    let total = (r.0.len() - 12 * n) / 16;
    if declared != 0 && declared != total {
        return Err(invalid("invalid arc count"));
    }
    let mut states = Vec::with_capacity(n);
    let mut edges = Vec::with_capacity(total);
    for _ in 0..n {
        let final_cost = f32::from_bits(r.u32()?);
        let count = r.count()?;
        if count > total - edges.len() || final_cost.is_nan() || final_cost == f32::NEG_INFINITY {
            return Err(invalid("invalid state record"));
        }
        let first = edges.len();
        let mut sorted = true;
        let mut last = 0;
        for arc in r.take(count * 16)?.chunks_exact(16) {
            let input = u32::from_le_bytes(arc[0..4].try_into().unwrap());
            let output = u32::from_le_bytes(arc[4..8].try_into().unwrap());
            let cost = f32::from_le_bytes(arc[8..12].try_into().unwrap());
            let dest = u32::from_le_bytes(arc[12..16].try_into().unwrap());
            if input > 255
                || output > 255
                || dest as usize >= n
                || cost.is_nan()
                || cost == f32::NEG_INFINITY
            {
                return Err(invalid("invalid byte arc"));
            }
            sorted &= last <= input;
            last = input;
            edges.push(Edge {
                mask: 0,
                input: input as u8,
                output: output as u8,
                cost,
                dest,
            });
        }
        if !sorted {
            edges[first..].sort_by_key(|e| e.input);
        }
        states.push(State {
            index: 0,
            start: first,
            end: edges.len(),
            final_cost,
        });
    }
    if !r.0.is_empty() {
        return Err(invalid("trailing data after graph"));
    }
    Ok(Fst::new(states, edges, start))
}

#[cfg(test)]
mod tests {
    use super::*;

    // A one-state transducer with unsorted, tied alternatives for 'a'.
    fn fixture(flags: u32) -> Vec<u8> {
        let mut data = 0x7eb2fdd6u32.to_le_bytes().to_vec();
        for name in [b"vector".as_slice(), b"standard"] {
            data.extend((name.len() as u32).to_le_bytes());
            data.extend(name);
        }
        data.extend(2u32.to_le_bytes());
        data.extend(flags.to_le_bytes());
        for v in [0i64, 0, 1, 3] {
            data.extend(v.to_le_bytes());
        }
        for (bit, symbol) in [(1, b'a'), (2, b'x')] {
            if flags & bit != 0 {
                data.extend(2_125_658_996u32.to_le_bytes());
                data.extend(0u32.to_le_bytes()); // empty table name
                data.extend((i64::from(symbol) + 1).to_le_bytes()); // next key
                data.extend(1i64.to_le_bytes()); // one entry
                data.extend(1u32.to_le_bytes());
                data.push(symbol);
                data.extend(i64::from(symbol).to_le_bytes());
            }
        }
        data.extend(0f32.to_le_bytes());
        data.extend(3i64.to_le_bytes());
        for (input, output) in [(b'b', b'z'), (b'a', b'x'), (b'a', b'y')] {
            data.extend(u32::from(input).to_le_bytes());
            data.extend(u32::from(output).to_le_bytes());
            data.extend(0f32.to_le_bytes());
            data.extend(0u32.to_le_bytes());
        }
        data
    }

    #[test]
    fn in_memory_graph_owns_its_data() {
        let graph = Fst::from_bytes(&fixture(0)).unwrap();
        assert_eq!(graph.rewrite("ab").unwrap().as_deref(), Some("xz"));
        assert!(
            matches!(Fst::from_bytes(&[]), Err(crate::Error::Io(e)) if e.kind() == ErrorKind::InvalidData)
        );
    }

    #[test]
    fn symbol_tables_and_alignment_flag() {
        for flags in 0..=7 {
            let g = decode(&fixture(flags)).unwrap();
            assert_eq!(
                g.rewrite("ab").unwrap().as_deref(),
                Some("xz"),
                "flags {flags}"
            );
        }
    }

    #[test]
    fn rejects_truncated_symbol_tables() {
        // The fixed header is 66 bytes. Truncate within either symbol table.
        let data = fixture(3);
        let symbols_len = data.len() - fixture(0).len();
        for end in 66..66 + symbols_len {
            assert!(decode(&data[..end]).is_err());
        }
    }

    #[test]
    fn panic_does_not_contaminate_the_next_search() {
        let g = decode(&fixture(0)).unwrap();
        let panic = std::panic::catch_unwind(|| {
            let bytes = std::iter::once(b'a').chain(std::iter::once_with(|| {
                panic!("interrupted with a pending transition")
            }));
            g.machine().run(bytes, &mut Vec::new()).unwrap();
        });
        assert!(panic.is_err());

        let other = decode(&fixture(0)).unwrap();
        assert_eq!(other.rewrite("ab").unwrap().as_deref(), Some("xz"));
    }

    #[test]
    fn rejected_input_leaves_workspace_clean() {
        let g = decode(&fixture(0)).unwrap();
        let mut m = g.machine();
        let mut out = Vec::new();
        assert!(m.step(b'a', &mut out).unwrap());
        assert_eq!(g.rewrite("aba!").unwrap(), None);
        assert!(m.run([b'b', 0], &mut out).unwrap());
        assert_eq!(out, b"xz");
        assert_eq!(g.rewrite("ba").unwrap().as_deref(), Some("zx"));
    }

    #[test]
    fn stable_ties_and_long_history() {
        let g = decode(&fixture(0)).unwrap();
        let actual = g.rewrite(&"ab".repeat(40000)).unwrap().unwrap();
        assert_eq!(actual, "xz".repeat(40000));
    }

    #[test]
    fn rejects_truncated_or_invalid_records() {
        let data = fixture(0);
        for n in 0..data.len() {
            assert!(decode(&data[..n]).is_err());
        }
        let arc = data.len() - 16;
        for (offset, value) in [
            (0, 0),
            (26, 3),
            (30, 8),
            (42, 1),
            (50, u32::MAX),
            (58, 4),
            (66, f32::NAN.to_bits()),
            (70, u32::MAX),
            (arc, 256),
            (arc + 4, 256),
            (arc + 8, f32::NAN.to_bits()),
            (arc + 12, 1),
        ] {
            let mut bad = data.clone();
            bad[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            assert!(decode(&bad).is_err(), "offset {offset}");
        }
    }
}
