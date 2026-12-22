use anyhow::Result;
use nemo_rs::Normalizer;

#[test]
#[ignore = "requires exporting fr, de, es and pt"]
fn language_specific_grammars() -> Result<()> {
    for (lang, words, decimal) in [
        ("fr", "quarante-deux !", "trois virgule quatorze"),
        ("de", "zwei und vierzig !", "drei komma eins vier"),
        ("es", "cuarenta y dos !", "tres coma catorce"),
        ("pt", "quarenta e dois!", "três vírgula um quatro"),
    ] {
        let n = Normalizer::load(format!("grammars/{lang}"))?;
        assert_eq!(n.normalize("3,14")?, decimal, "{lang}");
        let expected = format!("Café {words}");
        assert_eq!(n.normalize("Café 42 !")?, expected, "{lang}");
        let mut s = n.stream();
        let mut out = String::new();
        for part in ["Caf", "é ", "4", "2", " !"] {
            out.push_str(&s.push(part)?);
        }
        out.push_str(&s.finish()?);
        assert_eq!(out, expected, "{lang}");
    }
    Ok(())
}
