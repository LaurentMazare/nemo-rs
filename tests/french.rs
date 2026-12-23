use anyhow::Result;
use nemo_rs::{Fst, Normalizer};

fn french() -> Result<Normalizer> {
    let decode = |bytes: &[u8]| Fst::from_bytes(&zstd::decode_all(bytes)?);
    Ok(Normalizer::new(
        decode(include_bytes!("fixtures/fr/classify.fst.zst"))?,
        decode(include_bytes!("fixtures/fr/verbalize.fst.zst"))?,
        None,
    ))
}

#[test]
fn normalize_french() -> Result<()> {
    let n = french()?;
    for (input, expected) in [
        ("3,14", "trois virgule quatorze"),
        ("1/2", "un demi"),
        (
            "Le 14/07/2024",
            "Le quatorze juillet deux mille vingt-quatre",
        ),
        ("  Café 42 !  ", "Café quarante-deux !"),
    ] {
        assert_eq!(n.normalize(input)?, expected, "{input}");
    }
    Ok(())
}

#[test]
fn stream_french_across_word_and_digit_boundaries() -> Result<()> {
    let n = french()?;
    let mut stream = n.stream();
    assert_eq!(stream.push("Caf")?, "");
    assert_eq!(stream.push("é ")?, "");
    assert_eq!(stream.push("4")?, "Café");
    assert_eq!(stream.push("2")?, "");
    assert_eq!(stream.push(" !")?, " quarante-deux");
    assert_eq!(stream.finish()?, " !");
    Ok(())
}
