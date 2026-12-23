# French test graphs

These files contain the deterministic, cased French classifier and verbalizer
compiled from [NVIDIA NeMo-text-processing at f884147](https://github.com/NVIDIA/NeMo-text-processing/tree/f884147ccf39f2ccac3485288ce1246f15c5bf98/nemo_text_processing/text_normalization/fr).
The standard French grammar has no postprocessor.

To regenerate both files, follow the [export setup](../../../README.md#export-language-rules)
with the linked NeMo revision, Python 3.12 and the pinned dependencies. From the
nemo-rs root, run the following with the Zstandard CLI (tested with 1.5.7).

```sh
PYTHONPATH=../NeMo-text-processing .venv/bin/python examples/export.py --language fr
for graph in classify verbalize; do
    zstd -19 -f "grammars/fr/$graph.fst" -o "tests/fixtures/fr/$graph.fst.zst" || exit 1
done
cargo test --locked --test french
```

Update the two files together. The upstream grammar is licensed under
[Apache 2.0](../../../LICENSE-APACHE). The generated graphs are compressed
for use as test fixtures.

Copyright (c) 2021, 2025, NVIDIA CORPORATION. All rights reserved.
Copyright (c) 2022, 2023, NVIDIA CORPORATION & AFFILIATES. All rights reserved.
