use anyhow::{Context, Result};
use nemo_rs::Fst;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let fst = Fst::read(args.next().context("expected .fst file")?)?;
    let text = args.next().context("expected input text")?;
    println!("{}", fst.rewrite(&text)?.context("no matching path")?);
    Ok(())
}
