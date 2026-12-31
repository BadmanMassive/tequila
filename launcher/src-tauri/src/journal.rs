//! The journal of a session, which the native engine writes if it is asked to (`native/crates/tequila-journal`): what is chosen for it in the Debug tab.
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// Levels there is something for: none, totals and long frames, each frame and where the threads stood in long ones, single things (trees, objects, shadows, textures, buffers),
/// what each part of a frame costs the card.
pub const LEVELS: &[u8] = &[0, 1, 2, 3, 4, 5];
/// How often what stands at a moment is written, in the words `TEQUILA_JOURNAL_EVERY` takes.
pub const EVERY: [&str; 4] = ["frame", "10", "1s", "5s"];
/// What it can be about. (What every journal has is not asked for.)
pub const AREAS: [&str; 8] = ["picture", "vram", "card", "processor", "ram", "ssd", "shaders", "world"];

/// What the variables are called: the launcher sets them itself, and not at all while there is to be no journal.
pub const VARIABLES: [&str; 3] = ["TEQUILA_JOURNAL", "TEQUILA_JOURNAL_EVERY", "TEQUILA_JOURNAL_AREAS"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Journal {
    pub level: u8,
    pub every: String,
    /// The areas switched off, so that a new one is on.
    pub without: Vec<String>,
}

impl Default for Journal {
    fn default() -> Self {
        Journal { level: 0, every: "1s".into(), without: Vec::new() }
    }
}

impl Journal {
    /// Without what this launcher does not know: a file may be from another version.
    pub fn tidy(&mut self) {
        if !LEVELS.contains(&self.level) {
            self.level = LEVELS.iter().copied().filter(|&level| level < self.level).max().unwrap_or(0);
        }
        if !EVERY.contains(&self.every.as_str()) {
            self.every = Journal::default().every;
        }
        self.without.retain(|area| AREAS.contains(&area.as_str()));
        self.without.sort_unstable();
        self.without.dedup();
    }

    /// The game's variables for it.
    pub fn variables(&self) -> Vec<(&'static str, String)> {
        let mut known = self.clone();
        known.tidy();
        if known.level == 0 {
            return Vec::new();
        }
        let areas: Vec<_> = AREAS.into_iter().filter(|area| !known.without.iter().any(|off| off == area)).collect();
        // (With none of them there still is what every journal has.)
        let areas = if areas.is_empty() { "always".into() } else { areas.join(",") };
        VARIABLES.into_iter().zip([known.level.to_string(), known.every, areas]).collect()
    }
}

/// Where the engine puts them, made if there is none yet.
pub fn folder(data_dir: &Path) -> Result<PathBuf> {
    let folder = data_dir.join("7952987A").join("journal");
    fs::create_dir_all(&folder).context("Creating the journals' folder")?;
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_asked_for_unless_a_level_is_chosen() {
        let mut journal: Journal = serde_json::from_str("{}").unwrap();
        assert_eq!((journal.clone(), journal.variables()), (Journal::default(), Vec::new()));
        journal.level = 1;
        assert_eq!(journal.variables(), [("TEQUILA_JOURNAL", "1".into()), ("TEQUILA_JOURNAL_EVERY", "1s".into()), ("TEQUILA_JOURNAL_AREAS", AREAS.join(","))]);
        journal.without = AREAS.iter().filter(|area| **area != "vram").map(|area| area.to_string()).collect();
        assert_eq!(journal.variables()[2].1, "vram");
        journal.without.push("vram".into());
        assert_eq!(journal.variables()[2].1, "always");
    }

    #[test]
    fn what_another_version_wrote_is_brought_to_what_there_is() {
        let mut journal = Journal { level: 200, every: "hour".into(), without: ["vram", "sound", "vram"].map(String::from).to_vec() };
        journal.tidy();
        assert_eq!(journal, Journal { level: *LEVELS.last().unwrap(), every: "1s".into(), without: vec!["vram".into()] });
    }

    /// The engine's own list, and what the page shows.
    #[test]
    fn every_area_of_the_journal_can_be_chosen() {
        let table = include_str!("../../../native/crates/tequila-journal/src/areas.rs");
        let table = table.split("areas! {").nth(1).unwrap().split("\n}").next().unwrap();
        let known: Vec<_> = table.lines().filter_map(|line| line.trim().strip_suffix("\",")?.rsplit('"').next()).collect();
        assert_eq!(known, [&["always"][..], &AREAS].concat());
        let page = include_str!("../../src/journal-tab.ts");
        for word in AREAS.iter().chain(&EVERY) {
            assert!(page.contains(&format!("['{word}', ")), "{word}");
        }
        for level in LEVELS {
            assert!(page.contains(&format!("[{level}, ")), "{level}");
        }
    }
}
