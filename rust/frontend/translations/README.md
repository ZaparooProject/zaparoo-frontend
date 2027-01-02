# Translations

gettext catalogs bundled into the binary by `build.rs`
(`with_bundled_translations`), one per language at
`<lang>/LC_MESSAGES/frontend.po`, plus the template `frontend.pot`. The file
name is the gettext domain, which Slint takes from the crate name. English
is the source text in the `.slint` files and has no catalog.

These `.po` files are the canonical catalogs. Translators edit them directly
with any gettext editor (Poedit, Lokalize, Weblate).

## Updating after a string change

1. Mark every user-visible string with `@tr()` in a `.slint` file. Rust
   returns stable ids and structured values; the view composes the sentence.
2. Run `just tr-extract` to regenerate `frontend.pot` (`slint-tr-extractor`,
   no default context, so one msgid is one entry across components).
   `just lint` fails when the committed template is stale.
3. Merge the template into each catalog so new strings appear untranslated
   and source locations stay current:

   ```sh
   cd rust/frontend/translations
   for po in */LC_MESSAGES/frontend.po; do
       msgmerge --quiet --no-fuzzy-matching --no-wrap -o "$po.tmp" "$po" frontend.pot
       msgattrib --no-obsolete --no-wrap -o "$po" "$po.tmp"
       rm "$po.tmp"
   done
   ```

4. Fill the strings that are now empty in every catalog, in the same change
   (see "Who fills the strings" below).

## Who fills the strings

Every catalog ships complete. A new or reworded string gets a machine
translation in all languages in the change that adds it, and it ships like
any other: there is no "machine translated" mark and no review to wait for.
A translation with small mistakes is more useful than English, and easier
for a contributor to correct than to write from nothing.

- Keep a contributor's string for as long as its English is unchanged. Do
  not rewrite it in passing.
- When the English is reworded, start from the contributor's old string and
  change what the new wording needs.
- Use the words the catalog already uses for "token", "launcher", "reader"
  and the like, and the same form of address.
- Name pages in a path ("Settings > System > Credits") exactly as that
  catalog labels them.

## Adding a language

Language names are the directory names (`de`, `zh_CN`, ...). They must match
the Language setting exactly or by language part; see `apply_language` in
`src/lib.rs`. To add one:

1. Create `<lang>/LC_MESSAGES/frontend.po` from the template
   (`msginit --no-translator -l <lang> -i frontend.pot -o <lang>/LC_MESSAGES/frontend.po`).
2. Add the id to `LANGUAGES` in `rust/zaparoo-app/src/settings.rs` and its
   display name to the language vocabulary in `ui/settings.slint`.

See `docs/translations.md` for placeholders, plurals and locale resolution.
