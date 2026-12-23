# nemo-rs

Normalize English, French, German, Spanish and Portuguese text for speech synthesis in pure Rust, either one utterance at a time or as text arrives. Python and Pynini compile NeMo's rules offline. At runtime the Rust process loads the graphs for the selected language.

## Export language rules

Use a Rust toolchain supporting edition 2024. The exporter was tested on Linux with Python 3.12 and [NeMo-text-processing](https://github.com/NVIDIA/NeMo-text-processing) at commit `f884147ccf39f2ccac3485288ce1246f15c5bf98`. Run from this repository with a sibling NeMo checkout, adjusting the path as needed.

```sh
uv venv --python 3.12
uv pip install -r examples/requirements.txt
export PYTHONPATH=../NeMo-text-processing
# Export just French
.venv/bin/python examples/export.py --language fr
# Or export all five languages
for lang in en fr de es pt; do
    .venv/bin/python examples/export.py --language "$lang" || exit 1
done
```

[export.py](examples/export.py) builds the deterministic, cased normalizer in `grammars/<language>`. English is the default. An optional positional argument overrides the directory. Use a separate directory for each language.

All five languages require `classify.fst` and `verbalize.fst`. English and Portuguese also export `post.fst`. Rust applies it when present. French, German and Spanish keep NeMo's default spacing, which can include spaces before punctuation.

The `grammars/` directory is ignored by Git. For reproducible deployments, version the actual files as a set. Rebuilding can change the ordering of competing paths and affect outputs such as domain name capitalization.

## Run in Rust

```sh
cargo run --release --example normalize -- grammars/fr '3,14'
# trois virgule quatorze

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

Add `nemo-rs = { path = "../nemo-rs" }` to your dependencies. Load one normalizer per language and use a separate stream per utterance. Choose the directory explicitly based on your TTS language. There is no automatic language detection.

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

Each worker thread reuses one pair of search tables across streams and languages. The tables grow to fit the largest graph processed on that thread and remain allocated until it exits. Each stream keeps its active paths, output history and text buffers between calls. Streams can move between threads.

### Loading graphs from memory

Use `Fst::from_bytes` with trusted OpenFst files embedded in the binary or read into memory. Each graph owns its decoded data, so you can drop the input buffers immediately. Pass `None` as the third argument for grammars without a postprocessor.

```rust
use nemo_rs::{Fst, Normalizer};

fn embedded_english() -> nemo_rs::Result<Normalizer> {
    Ok(Normalizer::new(
        Fst::from_bytes(include_bytes!("../grammars/en/classify.fst"))?,
        Fst::from_bytes(include_bytes!("../grammars/en/verbalize.fst"))?,
        Some(Fst::from_bytes(include_bytes!("../grammars/en/post.fst"))?),
    ))
}
```

## How it works

The Rust reader decodes the exported graphs directly into flat arrays. At load time it computes which bytes can follow each input-epsilon path, including whether that path can finish at end of input. The weighted search uses these sets to skip impossible paths without reading ahead or changing tie order. It releases the output history shared by surviving paths, periodically discarding obsolete history. Completed classifier tokens are parsed and tried in field order permutations accepted by the verbalizer, respecting `preserve_order`. When present, the punctuation graph processes the spoken text incrementally.

- Streaming and whole-text normalization use the same code. Ambiguous inputs, especially quoted text, can delay emission until the end. Lookahead and memory use depend on the input. If a transducer exhausts its 32-bit output history IDs, normalization returns `Error::HistoryOverflow`.
- Rust can differ from Python NeMo on ambiguous number readings, gender, capitalization and punctuation. Coverage varies by language. The library does not implement optional Moses punctuation processing, audio-based selection or inverse normalization.
- `Fst::read` and `Fst::rewrite` also work with individual trusted little-endian OpenFst vector files (version 2, standard arcs) with tropical weights and byte labels. Label zero is epsilon, so embedded NUL is unsupported. Avoid negative-cost input-epsilon cycles. Extract individual graphs before loading FAR archives.

## Tests
The default suite tests whole-text and streaming normalization using compressed French graphs. It runs without Python or a local export. Zstandard is a dev dependency only. See [how to regenerate the fixtures](tests/fixtures/fr/README.md).

```sh
cargo test --release
# After exporting all five sets of graphs
cargo test --release -- --include-ignored
```

### Streaming benchmark

[benchmark.rs](examples/benchmark.rs) reads one JSON object per line, for example `{"id":"a","language":"es","turns":["3,14"]}`. It checks streaming against whole-text Rust output and emits JSONL with either an error or the normalized text and timing fields.

```sh
cargo run --release --example benchmark < benchmark_multilingual.jsonl > results.jsonl
```

The `ns` field measures elapsed time from stream creation through finish, including one push per Unicode scalar. The first non-whitespace emission is measured in input characters (`first_chars`) and microseconds (`first_us`). Both fields are null when no text is emitted before finish. Inputs are replayed as fast as possible. Loading graphs, JSON handling, upstream text generation and audio synthesis are excluded.

## License

The code in this repository is available under either the [MIT license](LICENSE-MIT) or [Apache License 2.0](LICENSE-APACHE), at your option. NeMo's grammar definitions and data are separate upstream materials. See the [NeMo license](https://github.com/NVIDIA/NeMo-text-processing/blob/main/LICENSE) and applicable notices when distributing generated graphs.
