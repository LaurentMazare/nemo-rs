use anyhow::{Context, Result};
use nemo_rs::Normalizer;
fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let n = Normalizer::load(args.next().context("expected grammar directory")?)?;
    if let Some(text) = args.next() {
        println!("{}", n.normalize(&text)?);
    } else {
        for line in std::io::stdin().lines() {
            println!("{}", n.normalize(&line?)?);
        }
    }
    Ok(())
}
