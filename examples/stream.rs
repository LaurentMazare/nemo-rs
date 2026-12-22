use anyhow::{Context, Result};
use nemo_rs::Normalizer;
fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let n = Normalizer::load(args.next().context("expected grammar directory")?)?;
    let mut stream = n.stream();
    for chunk in args {
        println!("{chunk:?} -> {:?}", stream.push(&chunk)?);
    }
    println!("finish -> {:?}", stream.finish()?);
    Ok(())
}
