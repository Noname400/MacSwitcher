use std::collections::BTreeSet;
use std::error::Error;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let source = args
        .next()
        .ok_or("Pass the UTF-8 word list and output path")?;
    let output = args.next().ok_or("Pass the output path")?;

    let mut words = BTreeSet::new();
    for line in BufReader::new(File::open(source)?).lines() {
        let line = line?.trim().to_lowercase();
        if !line.is_empty() && line.chars().all(|c| matches!(c, 'а'..='я' | 'ё')) {
            words.insert(line);
        }
    }

    let mut builder = fst::SetBuilder::new(BufWriter::new(File::create(output)?))?;
    for word in &words {
        builder.insert(word)?;
    }
    builder.finish()?;
    println!("Indexed {} Russian word forms", words.len());
    Ok(())
}
