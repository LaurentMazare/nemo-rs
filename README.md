# nemo-rs

Normalize written English for speech synthesis in pure Rust, either one utterance at a time or as text arrives. Python and Pynini compile NeMo's rules offline. At runtime the Rust process only needs three binary graphs.

## Export the English rules

Use a Rust toolchain supporting edition 2024. The exporter was tested on Linux with Python 3.12 and [NeMo-text-processing](https://github.com/NVIDIA/NeMo-text-processing) at commit `f884147ccf39f2ccac3485288ce1246f15c5bf98`. Run from this repository with a sibling NeMo checkout, adjusting the path as needed.

```sh
uv venv --python 3.12
uv pip install -r examples/requirements.txt
PYTHONPATH=../NeMo-text-processing .venv/bin/python examples/export.py grammars/en
```

[export.py](examples/export.py) builds the deterministic, cased English normalizer. Keep the resulting `classify.fst`, `verbalize.fst` and `post.fst` together. Generated graphs are ignored by Git. For reproducible deployments, version the actual files as a set. Rebuilding can change the ordering of competing paths and affect outputs such as domain name capitalization.

## Run in Rust

```sh
cargo run --release --example normalize -- grammars/en 'I bought 12kg of apples for $5.'
# I bought twelve kilograms of apples for five dollars.

cargo run --release --example stream -- grammars/en 'Meet me ' 'a' 't 3:30 pm ' 'tomorrow.'
# "Meet me " -> "Meet"
# "a" -> " me"
# "t 3:30 pm " -> " at"
# "tomorrow." -> " three thirty PM"
# finish -> " tomorrow."

cargo run --release --example rewrite -- grammars/en/classify.fst '$5'
# tokens { money { currency_maj: "dollars" integer_part: "five" } }
```

The [normalize example](examples/normalize.rs) also reads one utterance per line from stdin when the text argument is omitted. The [stream example](examples/stream.rs) treats each argument as one chunk, including its spaces. The [rewrite example](examples/rewrite.rs) runs a single graph.

## Use as a library

Add `nemo-rs = { path = "../nemo-rs" }` to your dependencies. Load the graphs once and use a separate stream per utterance.

```rust
use nemo_rs::Normalizer;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let n = Normalizer::load("grammars/en")?;
    assert_eq!(n.normalize("42")?, "forty two");

    let mut stream = n.stream();
    for chunk in ["Meet me ", "at 3:", "30 pm tomorrow."] {
        print!("{}", stream.push(chunk)?);
    }
    println!("{}", stream.finish()?);
    Ok(())
}
```

Pass valid UTF-8 chunks. Preserve whitespace between chunks and concatenate the returned strings verbatim. A push may return an empty string. Call `finish()` once at the end, even after punctuation. Discard a stream if any call fails.

## How it works

The runtime uses rustfst for loading and a weighted search over active states for inference. It releases the output history shared by surviving paths, periodically discarding obsolete history. Completed classifier tokens are parsed and tried in field order permutations accepted by the verbalizer, respecting `preserve_order`. The punctuation graph processes the spoken text incrementally.

- Streaming and whole-text normalization use the same code. Ambiguous inputs, especially quoted text, can delay emission until the end. There is no fixed bound on lookahead or memory.
- Only the exported English pipeline has been tested. It can differ from Python NeMo on ambiguous number readings, capitalization and punctuation. It does not implement optional Moses punctuation processing, audio-based selection or inverse normalization.
- `Fst::read` and `Fst::rewrite` also work with individual trusted OpenFst vector files with tropical weights and byte labels. Label zero is epsilon, so embedded NUL is unsupported. Avoid negative-cost input-epsilon cycles. Extract individual graphs before loading FAR archives.

## Tests

```sh
cargo test --release
# After exporting the English graphs
cargo test --release --test english -- --ignored
```

## License

The code in this repository is available under either the [MIT license](LICENSE-MIT) or [Apache License 2.0](LICENSE-APACHE), at your option. NeMo's grammar definitions and data are separate upstream materials. See the [NeMo license](https://github.com/NVIDIA/NeMo-text-processing/blob/main/LICENSE) and applicable notices when distributing generated graphs.
