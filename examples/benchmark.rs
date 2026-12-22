//! Replay single-turn JSONL rows with one Unicode scalar per push.
use anyhow::{Context, Result, ensure};
use nemo_rs::Normalizer;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Instant;

fn measure(n: &Normalizer, text: &str) -> Result<Value> {
    let whole = n.normalize(text)?;
    let start = Instant::now();
    let mut stream = n.stream();
    let mut out = String::new();
    let mut first = None;
    let mut first_us = None;
    for (i, c) in text.chars().enumerate() {
        let piece = stream.push(c.encode_utf8(&mut [0; 4]))?;
        if first.is_none() && !piece.trim().is_empty() {
            first = Some(i + 1);
            first_us = Some(start.elapsed().as_micros());
        }
        out.push_str(&piece);
    }
    out.push_str(&stream.finish()?);
    let elapsed = start.elapsed().as_nanos();
    ensure!(whole == out, "stream differs from whole utterance");
    Ok(json!({"output":out,"ns":elapsed,"first_chars":first,"first_us":first_us}))
}

fn main() -> Result<()> {
    let mut grammars = HashMap::new();
    for line in std::io::stdin().lines() {
        let r: Value = serde_json::from_str(&line?)?;
        let lang = r["language"].as_str().context("missing language")?;
        ensure!(
            matches!(lang, "en" | "fr" | "de" | "es" | "pt"),
            "unsupported language {lang}"
        );
        let turns = r["turns"].as_array().context("missing turns")?;
        ensure!(turns.len() == 1, "expected one turn");
        let text = turns[0].as_str().context("expected text")?;
        if !grammars.contains_key(lang) {
            grammars.insert(
                lang.to_owned(),
                Normalizer::load(format!("grammars/{lang}"))?,
            );
        }
        let mut row =
            measure(&grammars[lang], text).unwrap_or_else(|e| json!({"error":e.to_string()}));
        row["id"] = r["id"].clone();
        row["language"] = json!(lang);
        println!("{row}");
    }
    Ok(())
}
