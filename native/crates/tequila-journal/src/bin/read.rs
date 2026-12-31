//! Reads a journal: `tequila-journal <file.tqj>` says what is in it, `tequila-journal <file.tqj> csv` puts a table for each kind of record beside it,
//! `tequila-journal <file.tqj> trace` a timeline that <https://ui.perfetto.dev> opens, and `.. trace 18:31:40 18:31:50` one of that part with every change in it.
//! `tequila-journal <file.tqj> compare <other.tqj>` sets the numbers of two side by side.
//! `tequila-journal <file.tqj> mark <number> [<seconds>]` tells of the 30 or so many seconds before a moment that was marked with the key, in words and as a timeline.
//! `tequila-journal <file.tqj> pictures <number>` makes PNG files of the frames the lab wrote down whole behind a mark, and says what differs between the two.
//! A `programs.txt` beside the file names the programs of journals that have only their numbers: a line each, the number first and the name last.
use std::collections::HashMap;
use std::path::Path;
use std::process::ExitCode;

use tequila_journal::file::Journal;
use tequila_journal::{compare, csv, pictures, summary, trace};

fn main() -> ExitCode {
    let all: Vec<String> = std::env::args().skip(1).collect();
    let done = match all.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [file] => read(file).map(|journal| print!("{}", summary::of(&journal))),
        [file, "csv"] => read(file).and_then(|journal| tables(Path::new(file), &journal)),
        [file, "trace"] => read(file).and_then(|journal| timeline(Path::new(file), trace::of(&journal, None))),
        [file, "trace", from, to] => read(file).and_then(|journal| timeline(Path::new(file), trace::of(&journal, Some(trace::part(&journal, from, to)?)))),
        [file, "mark", n] => read(file).and_then(|journal| mark(Path::new(file), &journal, n, "30")),
        [file, "mark", n, seconds] => read(file).and_then(|journal| mark(Path::new(file), &journal, n, seconds)),
        [first, "compare", second] => both(first, second),
        [file, "pictures", n] => frames(Path::new(file), n),
        [file, "at", n] => point(file, n, "50", "50"),
        [file, "at", n, x, y] => point(file, n, x, y),
        _ => Err("tequila-journal <file.tqj> [csv | trace [<from> <to>] | compare <other.tqj> | mark <number> [<seconds before>] | pictures <number> | at <number of a mark> [<% from the left> <% from the top>]]".into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

fn read(file: &str) -> Result<Journal, String> {
    let from = std::fs::File::open(file).map_err(|e| format!("{file}: {e}"))?;
    let mut journal = Journal::read(std::io::BufReader::new(from)).map_err(|e| format!("{file}: {e}"))?;
    if let Ok(names) = std::fs::read_to_string(Path::new(file).with_file_name("programs.txt")) {
        journal.name_programs(&names);
    }
    Ok(journal)
}

fn mark(file: &Path, journal: &Journal, said: &str, before: &str) -> Result<(), String> {
    let n = said.parse().map_err(|_| format!("{said}: no number of a mark"))?;
    let before = before.parse().ok().filter(|s: &f64| s.is_finite() && *s >= 0.0).ok_or_else(|| format!("{before}: no number of seconds"))?;
    let (words, from, to) = summary::marked(journal, n, before)?;
    for (end, text) in [("txt", format!("\u{feff}{}", words.replace('\n', "\r\n"))), ("trace.json", trace::of(journal, Some((from, to))))] {
        let to = file.with_extension(format!("mark-{n}.{end}"));
        std::fs::write(&to, text).map_err(|e| format!("{}: {e}", to.display()))?;
        println!("{}", to.display());
    }
    Ok(())
}

/// What stands at a point of a mark's picture; in its middle, if nobody says where.
fn point(file: &str, n: &str, x: &str, y: &str) -> Result<(), String> {
    let number = |said: &str| said.parse::<f64>().ok().filter(|n| (0.0..=100.0).contains(n)).ok_or_else(|| format!("{said}: no number from 0 to 100"));
    let mark = n.parse().map_err(|_| format!("{n}: no number of a mark"))?;
    print!("{}", tequila_journal::point::at(&read(file)?, mark, [number(x)?, number(y)?])?);
    Ok(())
}

fn frames(file: &Path, n: &str) -> Result<(), String> {
    let sheet = |which: &str| file.with_extension(format!("mark-{n}{which}"));
    let (first, second) = (sheet("a"), sheet("b"));
    let there = second.with_file_name(format!("{}-targets.txt", second.file_name().unwrap_or_default().to_string_lossy())).exists();
    // (The journal knows what the game calls its programs, if a burst or the lab met them.)
    let names: HashMap<String, String> = read(&file.to_string_lossy()).map(|journal| {
        let own = journal.later.iter().filter(|(_, what, _)| what.starts_with("drawn by "));
        own.map(|(_, _, said)| (pictures::programs(said.split(' ')), summary::short(said))).collect()
    })?;
    let text = pictures::tell(&first, there.then_some(&*second), &|programs| names.get(programs).cloned())?;
    print!("{text}");
    let to = file.with_extension(format!("mark-{n}.pictures.txt"));
    std::fs::write(&to, format!("\u{feff}{}", text.replace('\n', "\r\n"))).map_err(|e| format!("{}: {e}", to.display()))
}

/// The comparison goes to the screen and beside the first file.
fn both(first: &str, second: &str) -> Result<(), String> {
    let name = |file: &str| Path::new(file).file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let text = compare::of(&read(first)?, &read(second)?, [&name(first), &name(second)]);
    print!("{text}");
    let to = Path::new(first).with_extension("compare.txt");
    // (As the summary is written, so that every editor on Windows takes it for what it is.)
    std::fs::write(&to, format!("\u{feff}{}", text.replace('\n', "\r\n"))).map_err(|e| format!("{}: {e}", to.display()))
}

fn timeline(file: &Path, text: String) -> Result<(), String> {
    let to = file.with_extension("trace.json");
    std::fs::write(&to, text).map_err(|e| format!("{}: {e}", to.display()))?;
    println!("{}", to.display());
    Ok(())
}

fn tables(file: &Path, journal: &Journal) -> Result<(), String> {
    for (at, kind) in journal.kinds.iter().enumerate() {
        if journal.records.iter().any(|r| r.kind == at)
            && let Some(table) = csv::of(journal, &kind.name)
        {
            let to = file.with_extension(format!("{}.csv", kind.name));
            std::fs::write(&to, table).map_err(|e| format!("{}: {e}", to.display()))?;
            println!("{}", to.display());
        }
    }
    Ok(())
}
