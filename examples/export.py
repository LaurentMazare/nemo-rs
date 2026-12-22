"""Compile deterministic English text normalization into byte-labeled vector FSTs."""
import argparse
from pathlib import Path

from nemo_text_processing.text_normalization.normalize import Normalizer


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, nargs="?", default=Path("grammars/en"))
    args = parser.parse_args()
    args.directory.mkdir(parents=True, exist_ok=True)
    normalizer = Normalizer(input_case="cased", lang="en", deterministic=True, post_process=True)
    for name, rule in [
        ("classify", normalizer.tagger),
        ("verbalize", normalizer.verbalizer),
        ("post", normalizer.post_processor),
    ]:
        path = args.directory / f"{name}.fst"
        graph = rule.fst
        graph.arcsort("ilabel").write(str(path))
        print(f"{path}: {graph.num_states()} states")


if __name__ == "__main__":
    main()
