// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

#![allow(
    clippy::panic,
    clippy::expect_used,
    reason = "build scripts communicate failure by panicking; there is no richer channel to cargo"
)]

use std::fmt::Write as _;

fn main() {
    // Every `assets/systems/<id>.png`, its half-size copy in
    // `assets/systems-half/`, and `assets/systems-color/<id>.png` becomes an
    // `include_bytes!` entry, so the binary carries the logo art itself and
    // ships as one file. See `src/system_logos.rs`.
    embed_logo_table("systems", "system_logos_table.rs", "EMBEDDED_LOGOS");
    embed_logo_table(
        "systems-half",
        "system_half_logos_table.rs",
        "EMBEDDED_HALF_LOGOS",
    );
    embed_logo_table(
        "systems-color",
        "system_color_logos_table.rs",
        "EMBEDDED_COLOR_LOGOS",
    );
    embed_library_icons();
    embed_license();
    // One configuration for every target: fonts imported by the .slint
    // files are embedded as files and registered with the runtime font
    // stack on startup (see `src/fonts.rs`), on MiSTer as on the desktop.
    // The MiSTer build used to pre-render glyphs here at a fixed size
    // ladder (`EmbedForSoftwareRenderer`); that path has no text shaping.
    // Translations are bundled from translations/<lang>/LC_MESSAGES/
    // frontend.po (the file name is the crate name, which Slint uses as
    // the gettext domain) and selected at runtime by `apply_language` in
    // lib.rs. No default context: one msgid is one entry, so identical
    // source strings share one translation across components.
    let manifest_dir = std::path::PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"),
    );
    // The Update screen lives in the `zaparoo-update` crate: an empty
    // stand-in here, the real module in official builds. Both publish the
    // directory of their `.slint` files (and, for the real one, their
    // translation catalogs) through cargo metadata.
    let update_ui = std::env::var_os("DEP_ZAPAROO_UPDATE_UI_DIR")
        .expect("zaparoo-update publishes its ui directory");
    let update_translations = std::env::var_os("DEP_ZAPAROO_UPDATE_TRANSLATIONS_DIR")
        .filter(|dir| !dir.is_empty())
        .map(std::path::PathBuf::from);
    println!("cargo:rerun-if-changed=translations");
    let translations = stage_translations(&manifest_dir, update_translations.as_deref());
    let config = slint_build::CompilerConfiguration::new()
        .with_library_paths(std::collections::HashMap::from([
            (
                "zaparoo-update".to_string(),
                std::path::PathBuf::from(update_ui),
            ),
            ("zaparoo-ui".to_string(), manifest_dir.join("ui")),
        ]))
        .with_bundled_translations(translations)
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/app.slint", config)
        .unwrap_or_else(|e| panic!("slint compile failed: {e}"));
}

/// The catalogs Slint bundles: the frontend's own, plus the Update module's
/// when it brings some. Both use the crate-name domain (`frontend.po`), so
/// each language's module catalog is appended to the frontend's, minus its
/// header and any msgid the frontend already translates: one msgid is one
/// entry, and the frontend's wording wins.
fn stage_translations(
    manifest_dir: &std::path::Path,
    module: Option<&std::path::Path>,
) -> std::path::PathBuf {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"))
        .join("translations");
    let _ = std::fs::remove_dir_all(&out);
    let own = manifest_dir.join("translations");
    let Some(module) = module else {
        return own;
    };
    println!("cargo:rerun-if-changed={}", module.display());
    for entry in std::fs::read_dir(&own)
        .unwrap_or_else(|e| panic!("read {}: {e}", own.display()))
        .filter_map(Result::ok)
    {
        let lang = entry.file_name();
        let catalog = std::path::Path::new("LC_MESSAGES").join("frontend.po");
        let Ok(base) = std::fs::read_to_string(entry.path().join(&catalog)) else {
            continue;
        };
        let merged = match std::fs::read_to_string(module.join(&lang).join(&catalog)) {
            Ok(extra) => merge_catalogs(&base, &extra),
            Err(_) => base,
        };
        let dest = out.join(&lang).join(&catalog);
        std::fs::create_dir_all(dest.parent().expect("catalog has a parent"))
            .unwrap_or_else(|e| panic!("create {}: {e}", dest.display()));
        std::fs::write(&dest, merged).unwrap_or_else(|e| panic!("write {}: {e}", dest.display()));
    }
    out
}

/// The identity of a catalog entry: its `msgid` and `msgid_plural` lines,
/// continuation lines included.
fn entry_key(block: &str) -> String {
    let mut key = String::new();
    let mut in_id = false;
    for line in block.lines() {
        if line.starts_with("msgid") {
            in_id = true;
        } else if line.starts_with("msgstr") || line.starts_with("msgctxt") {
            in_id = false;
        }
        if in_id {
            key.push_str(line);
            key.push('\n');
        }
    }
    key
}

/// Appends `extra`'s entries to `base`, skipping `extra`'s header and any
/// entry `base` already has.
fn merge_catalogs(base: &str, extra: &str) -> String {
    let mut seen: std::collections::HashSet<String> = base.split("\n\n").map(entry_key).collect();
    let mut merged = base.trim_end().to_string();
    for block in extra.split("\n\n").skip(1) {
        let block = block.trim_matches('\n');
        if block.is_empty() || !seen.insert(entry_key(block)) {
            continue;
        }
        merged.push_str("\n\n");
        merged.push_str(block);
    }
    merged.push('\n');
    merged
}

/// Writes `$OUT_DIR/LICENSE.txt.deflate`: `LICENSE.txt` (the license and
/// notices file `just notices` generates) compressed, about a twentieth of
/// its size, for the Credits screen (`src/credits.rs`) to inflate while it
/// is open.
fn embed_license() {
    let manifest_dir = std::path::PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"),
    );
    let source = manifest_dir.join("LICENSE.txt");
    println!("cargo:rerun-if-changed={}", source.display());
    let text = std::fs::read(&source).expect("LICENSE.txt; run `just notices`");
    let packed = miniz_oxide::deflate::compress_to_vec(&text, 10);
    let out_dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    std::fs::write(out_dir.join("LICENSE.txt.deflate"), packed).expect("write LICENSE.txt.deflate");
}

/// Writes `$OUT_DIR/library_icons_table.rs`: every
/// `resources/images/library/<name>.svg`, the Hub's built-in tile icons, as
/// `include_str!`, sorted by name. See `src/glyphs.rs`.
fn embed_library_icons() {
    let manifest_dir = std::path::PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"),
    );
    let out_dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let dir = manifest_dir.join("../../resources/images/library");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut icons: Vec<(String, std::path::PathBuf)> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "svg"))
        .map(|path| {
            let name = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .expect("svg file stem")
                .to_string();
            (name, path)
        })
        .collect();
    icons.sort();
    let mut table = String::from(
        "/// Built-in icon name to its SVG source, sorted by name (generated by build.rs).\n\
         pub static LIBRARY_ICONS: &[(&str, &str)] = &[\n",
    );
    for (name, path) in &icons {
        println!("cargo:rerun-if-changed={}", path.display());
        let _ = writeln!(
            table,
            "    ({name:?}, include_str!({:?})),",
            path.display().to_string()
        );
    }
    table.push_str("];\n");
    std::fs::write(out_dir.join("library_icons_table.rs"), table)
        .unwrap_or_else(|e| panic!("write library_icons_table.rs: {e}"));
}

/// Writes `$OUT_DIR/<table_file>`: every `assets/<subdir>/<id>.png` as
/// `include_bytes!`, sorted by id, as `pub static <table_name>`.
fn embed_logo_table(subdir: &str, table_file: &str, table_name: &str) {
    let manifest_dir = std::path::PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"),
    );
    let out_dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let logos_dir = manifest_dir.join("assets").join(subdir);
    println!("cargo:rerun-if-changed={}", logos_dir.display());
    let mut logos: Vec<(String, std::path::PathBuf)> = std::fs::read_dir(&logos_dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", logos_dir.display()))
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "png"))
        .map(|path| {
            let id = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .expect("png file stem")
                .to_string();
            (id, path)
        })
        .collect();
    logos.sort();
    let mut table = format!(
        "/// System id to embedded PNG bytes, sorted by id (generated by build.rs).\n\
         pub static {table_name}: &[(&str, &[u8])] = &[\n",
    );
    for (id, path) in &logos {
        println!("cargo:rerun-if-changed={}", path.display());
        let _ = writeln!(
            table,
            "    ({id:?}, include_bytes!({:?})),",
            path.display().to_string()
        );
    }
    table.push_str("];\n");
    std::fs::write(out_dir.join(table_file), table)
        .unwrap_or_else(|e| panic!("write {table_file}: {e}"));
}
