use nemo_rs::{Error, Normalizer};
use std::error::Error as _;
use std::path::Path;

#[test]
fn missing_grammar_preserves_path_and_source() {
    let dir = Path::new("tests/missing-grammars");
    let err = Normalizer::load(dir).err().expect("missing classifier");
    assert!(matches!(&err, Error::LoadFst { path, .. } if path == &dir.join("classify.fst")));
    assert!(err.source().is_some());
}
