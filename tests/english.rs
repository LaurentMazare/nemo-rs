use anyhow::Result;
use nemo_rs::Normalizer;

#[test]
#[ignore = "requires examples/export.py"]
fn english() -> Result<()> {
    let n = Normalizer::load("grammars/en")?;
    let mut s = n.stream();
    assert_eq!(s.push("Meet me ")?, "Meet");
    assert_eq!(s.push("a")?, " me");
    assert_eq!(
        s.push("t 3:30 pm tomorrow.")? + &s.finish()?,
        " at three thirty PM tomorrow."
    );
    for (input, expected) in [
        (
            "I bought 12kg of apples for $5.",
            "I bought twelve kilograms of apples for five dollars.",
        ),
        ("   42 \n", "forty two"),
        (" \t", ""),
        ("007", "zero zero seven"),
        ("$12.05", "twelve dollars five cents"),
        ("Café au lait.", "Café au lait."),
    ] {
        assert_eq!(n.normalize(input)?, expected);
        let mut s = n.stream();
        let mut out = String::new();
        for ch in input.chars() {
            out.push_str(&s.push(&ch.to_string())?);
        }
        out.push_str(&s.finish()?);
        assert_eq!(out, expected);
    }
    assert!(matches!(n.normalize("a\0b"), Err(nemo_rs::Error::NulInput)));
    Ok(())
}
