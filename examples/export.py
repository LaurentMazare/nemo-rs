"""Compile deterministic NeMo normalization into byte-labeled vector FSTs."""
import argparse
from pathlib import Path

from nemo_text_processing.text_normalization.normalize import Normalizer

LANGUAGES = ("en", "fr", "de", "es", "pt")


def export(language, directory):
    directory.mkdir(parents=True, exist_ok=True)
    normalizer = Normalizer(input_case="cased", lang=language, deterministic=True, post_process=True)
    post = directory / "post.fst"
    if normalizer.post_processor is None and post.exists():
        raise FileExistsError(f"Unexpected {post}. Export to a clean directory.")
    for name, rule in [
        ("classify", normalizer.tagger),
        ("verbalize", normalizer.verbalizer),
        ("post", normalizer.post_processor),
    ]:
        path = directory / f"{name}.fst"
        if rule is None:
            continue
        graph = rule.fst
        graph.arcsort("ilabel").write(str(path))
        print(f"{path}: {graph.num_states()} states")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--language", choices=LANGUAGES, default="en")
    parser.add_argument("directory", type=Path, nargs="?", help="defaults to grammars/<language>")
    args = parser.parse_args()
    export(args.language, args.directory or Path("grammars") / args.language)


if __name__ == "__main__":
    main()
