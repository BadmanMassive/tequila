// SPDX-License-Identifier: GPL-3.0-or-later
//! Fixes of players' bugs that a merge or a new feature must not take out again.
//!
//! Each has tests of its own for what it does. Those still pass when the one line that switches it on is lost, or when a switch that was turned off for a
//! bug comes back on. That is what is looked at here, in both versions.
use std::path::PathBuf;

fn text(path: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The lines of a file that are run: no notes, and nothing behind its first tests.
fn run_lines(path: &str) -> String {
    let all = text(path).replace("\r\n", "\n");
    let all = all.split("\n#[cfg(test)]\nmod tests {").next().unwrap_or_default().to_owned();
    all.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n")
}

const CLASSIC: &str = "apps/larp/src/run.rs";
const ENGINE: &str = "native/crates/tequila-pc/src/engine/mod.rs";

/// What was wrong, where it is put right, and the call that does it.
const SWITCHED_ON: &[(&str, &str, &str)] = &[
    ("saves fail at a high frame rate", CLASSIC, "crate::buffer_deadline::install("),
    ("saves fail at a high frame rate", ENGINE, "buffer_deadline::install("),
    ("waves are too fast at a high frame rate", CLASSIC, "crate::water_step::install("),
    ("waves are too fast at a high frame rate", ENGINE, "water_step::install("),
    ("street lamps do not light the road from afar", CLASSIC, "crate::street_lamps::install("),
    ("street lamps do not light the road from afar", ENGINE, "street_lamps::install("),
    ("dots in leaves, hair and shadows", "apps/larp/src/hooks.rs", "crate::long_noise::hand_over("),
    ("dots in leaves, hair and shadows", "native/crates/tequila-pc/src/render/buffers.rs", "long_noise::hand_over("),
    ("trees above the game's quality vanish", CLASSIC, "crate::tree_quality::install("),
    ("trees above the game's quality vanish", ENGINE, "tree_quality::install("),
    ("mirrored leaves are solid", CLASSIC, "larp_rays::install("),
    ("mirrored leaves are solid", CLASSIC, "larp_rays::frame("),
    ("mirrored leaves are solid", ENGINE, "larp_rays::install("),
    ("mirrored leaves are solid", "native/crates/tequila-pc/src/engine/jobs.rs", "larp_rays::frame("),
    ("Impulse VI and Tequila both drive the triggers", "crates/larp-hle/src/modules/gameinput/impulse.rs", "impulse_vi.asi"),
    ("glass under water has stripes", "crates/larp-shader/src/emit/shader.rs", "bitcode::Module::water_rule"),
    ("lit windows flicker", "crates/larp-shader/src/emit/shader.rs", "bitcode::Module::window_rule"),
    ("mirrored leaves are solid", "crates/larp-shader/src/emit/shader.rs", "bitcode::Module::holes_rule"),
    ("rain is a broken line of dots", "crates/larp-shader/src/emit/shader.rs", "bitcode::Module::rain_width_rule"),
    ("rain is a broken line of dots", "crates/larp-shader/src/emit/shader.rs", "bitcode::Module::rain_fade_rule"),
];

#[test]
fn every_past_fix_is_still_switched_on() {
    let lost: Vec<_> = SWITCHED_ON.iter().filter(|(_, file, call)| !run_lines(file).contains(call)).collect();
    assert!(lost.is_empty(), "these fixes are no longer switched on: {lost:#?}");
}

/// Every one can be turned off by a player who has trouble with it, and the launcher's Debug tab knows how.
#[test]
fn every_past_fix_has_its_switch_in_the_launcher() {
    let known = text("launcher/src/debug-variables.json");
    for switch in [
        "LARP_BUFFER_DEADLINE", "LARP_WATER_STEP", "LARP_STREET_LAMPS", "LARP_LONG_NOISE", "LARP_MESH_PACK", "LARP_WATER_CELLS", "LARP_TOWER_WINDOWS",
        "LARP_RAIN_WIDTH",
    ] {
        assert!(known.contains(&format!("\"name\": \"{switch}\"")), "{switch}");
    }
}

/// Classic's changes to the engine, one behind the other as at a start (`run.rs`): each is in, and none has undone another.
#[test]
#[ignore = "needs the game's program (TEQUILA_TEST_PROGRAM)"]
fn classics_fixes_go_in_together() {
    const PLACES: [(&str, &[usize]); 3] = [
        ("LARP_STREET_LAMPS", &[0x3D7_5FA4, 0xB0_C9BD]),
        ("LARP_WATER_STEP", &[0x262_66F3, 0xAA_2A63, 0xAA_2A9A]),
        ("LARP_BUFFER_DEADLINE", &[0x142_0E90, 0x259_67D0]),
    ];
    let real = crate::real::Real::new();
    let build = crate::poolfix::image::BUILD;
    let read = || PLACES.map(|(_, at)| at.iter().map(|rva| real.get::<[u8; 5]>(*rva)).collect::<Vec<_>>());
    let mut were = read();
    let mut look = |step: usize| {
        let are = read();
        for (n, (name, places)) in PLACES.iter().enumerate() {
            for (i, rva) in places.iter().enumerate() {
                assert_eq!(are[n][i] != were[n][i], n == step, "{name} at title+{rva:#x}, after {}", PLACES[step].0);
            }
        }
        were = are;
    };
    // SAFETY: a copy of the program, of which nothing runs.
    unsafe {
        assert!(crate::tree_quality::install(build, real.base).unwrap(), "the trees' fix is not in");
        crate::street_lamps::install(build, real.base);
        look(0);
        crate::water_step::install(build, real.base);
        look(1);
        crate::buffer_deadline::install(build, real.base).unwrap();
        look(2);
    }
}
