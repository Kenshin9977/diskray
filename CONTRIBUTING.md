# Contributing

Bug reports and ideas: [open an issue](https://github.com/Kenshin9977/diskray/issues). Code: a pull
request against `master`; `cargo fmt`, `cargo clippy --all-targets -- -D warnings` and `cargo test`
must pass.

## Translations

No Rust needed. Each language is one plain-text file in [`locales`](locales), in the gettext
format that [Poedit](https://poedit.net) (free) and every translation tool open:

```
#: src/ui/finder.rs
msgid "Supprimer les dossiers vides"
msgstr "Delete empty folders"
```

`msgid` is the French source text, `msgstr` its translation. The `#:` line says where the text is
used. Not sure what the French means? [`en.po`](locales/en.po) has the English for every line.

### Fix or finish a language

Edit `locales/<language>.po`, in Poedit or any text editor, and open a pull request (GitHub lets
you edit a file in the browser: open it, click the pencil). A line left empty shows in English, so
a partial translation is welcome; lines marked `#, fuzzy` are ignored until someone checks them.

A few rules, checked by the tests:

- keep every `{}`: diskray puts a number, a size or a name there, in order;
- the size units line `o Ko Mo Go To` takes five units separated by spaces;
- `>1Go`, `>2ans` and `:doublons` are filters typed in the search bar: translate them with words
  the filter understands (`>1GB`, `>2y`, `:duplicates` always work). To add words in your language
  (`anos`, `лет`…), say so in the pull request or add them to `src/filter.rs`;
- key names as your Windows prints them (`Del`, `Shift`, `Ctrl`, `Enter`…).

### Add a language

1. Copy [`locales/diskray.pot`](locales/diskray.pot) to `locales/<code>.po`, where the code is the
   [language tag](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-lcid/a9eac961-e77d-41a6-90a5-ce1a8b0cdb9c)
   Windows uses: `it`, `pl`, `pt-PT`, `zh-Hant`… (a language without region also serves every
   region; `pt-BR` serves Portugal too until a `pt-PT` exists).
2. Add these lines to the header at the top (the block with an empty `msgid`):

   ```
   "Language: it\n"
   "X-Language-Name: Italiano\n"
   "X-Decimal-Separator: ,\n"
   "X-Thousands-Separator: .\n"
   ```

   `X-Language-Name` is the name in its own language, as shown in the settings. A separator that is
   a space is written as its code point, `U+00A0` or `U+202F`.
3. Translate, then open a pull request. The file is built into the exe: nothing else to change.
   diskray picks it on Windows set to that language, and it appears in *Settings › Language*.

Right-to-left languages (Arabic, Hebrew, Persian) cannot be shown yet: the interface library
does not lay out right-to-left text.

### For developers

Texts in the code are French, inside `tr("…")`, `trf("…", &[…])`, or `n_("…")` for a text
translated later (in a list or a constant). After adding or changing one:

```
cargo test --lib update_locales -- --ignored --nocapture
```

rewrites `locales/diskray.pot` from the code and every `.po` in the same order (translations
kept, new texts empty, removed ones dropped), and prints how complete each language is. Then fill
the English in `locales/en.po`: the tests require it. Other languages fall back to English until
someone translates them. `DISKRAY_NEW_LANG=it` with the same command starts `locales/it.po`.
