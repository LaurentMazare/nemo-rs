use anyhow::{Context, Result, ensure};
use itertools::Itertools;
// Parse a nested NeMo record, keeping the field order and the original quoted values.
pub(crate) fn record(src: &mut &str) -> Result<(usize, Vec<String>)> {
    let mut fields = vec![];
    let mut count = 1;
    let mut preserve = false;
    loop {
        *src = src.trim_start_matches(' ');
        if let Some(rest) = src.strip_prefix('}') {
            *src = rest;
            break;
        }
        let i = src.find([':', ' ']).context("field name")?;
        let key = &src[..i];
        *src = src[i..].trim_start_matches(' ');
        let options = if let Some(rest) = src.strip_prefix('{') {
            *src = rest;
            let (n, opts) = record(src)?;
            count *= n;
            opts.into_iter()
                .map(|s| format!(" {key} {{ {s} }} "))
                .collect()
        } else {
            *src = src.strip_prefix(": ").context("colon")?;
            let end = if key == "preserve_order" {
                preserve = true;
                ensure!(src.starts_with("true"));
                4
            } else {
                ensure!(src.starts_with('"'));
                src.find("\" ").context("end quote")? + 1
            };
            let val = &src[..end];
            *src = &src[end..];
            vec![format!("{key}: {val} ")]
        };
        fields.push(options);
        count *= fields.len();
        ensure!(count <= 729, "permutation limit");
    }
    let mut out = vec![];
    for order in fields
        .iter()
        .permutations(fields.len())
        .take(if preserve { 1 } else { count })
    {
        for parts in order.into_iter().multi_cartesian_product() {
            out.push(parts.into_iter().map(String::as_str).collect::<String>());
        }
    }
    Ok((count, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_and_nested_fields() -> Result<()> {
        let mut input = r#"money { currency_maj: "dollars" integer_part: "five" } } tail"#;
        let (_, v) = record(&mut input)?;
        assert_eq!(v.len(), 2);
        assert!(v[0].contains("money { currency_maj"));
        assert!(v[1].contains("money { integer_part"));
        assert_eq!(input, " tail");
        let (_, fixed) = record(&mut r#"a: "one" b: "two" preserve_order: true }"#)?;
        assert_eq!(fixed.len(), 1);
        Ok(())
    }
}
