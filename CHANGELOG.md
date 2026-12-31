# Changelog

Each release takes its text from its section here. A section starts with
`## [version]`, the same version as in `Cargo.toml` and the tag (`v0.1.0`).

## [0.1.1] - 2026-12-31

The first build on the release page. It has everything listed under 0.1.0, in short:

- Browse, search, export, import, rename and delete the files of `.arc` archives and Mod
  folders; nothing on disk changes until you save.
- Search inside scripts and text files (`text:`, the `TXT` button), with the places marked
  in the preview.
- Preset and Menu tabs with pictures and icons, and editors for presets and `.menu` files.
- Help window (F1), a welcome card on the first start, and the animated RGB wave.

Changed since 0.1.0: release builds run on our own Windows runner.

## [0.1.0] - 2026-12-30

The first release.

- Opens single `.arc` archives or scans whole game folders (CM3D2, COM3D2, COM3D2.5);
  only the tables at the end of each archive are read.
- Searches all files of all open archives while you type, with filters (`ext:`, `name:`,
  `path:`, `arc:`, `size:`, `is:crc`, `ver:`) and `-` to leave words out.
- `text:` and the `TXT` button search inside scripts and text files (UTF-8, Shift-JIS,
  UTF-16).
- Buttons in the search bar (`NAME`, `PATH`, `ARC`, `TXT`, `" "`) say where words are
  looked for; `|` splits the search into one part per button.
- The extension chips filter the list on the first click and also hide archives without
  hits on the second.
- The text preview marks what was searched for, opens at the first place and goes from
  place to place with the arrows or F3 / Shift+F3.
- Exports, imports, replaces, renames and deletes many files at once; changes stay in
  memory until you save, and saving swaps the archive in with one rename.
- Menu tab: all items by category with icons, a `.menu` editor, and the buttons `ITEM`,
  `FILE`, `DESC` and `USES`.
- Preset tab: all presets with their pictures, which items are official, from a mod or
  missing, and the buttons `FILE` and `WEARS`. Edits items, body values and colours, also
  for CR EditSystem presets.
- Opens loose-file folders such as the Mod folder like archives, and packs them into an
  `.arc`.
- Textures as PNG and back, models in 3D, previews of pictures, scripts and binary files.
- Help window (F1, Help menu): a page per tab, search, saving, keys and common problems.
- A welcome card on the very first start, with "Scan the game folder" and "Show me around".
- The animated RGB wave in the menu bar; it rests while the window is in the background and
  can be turned off under Options.
