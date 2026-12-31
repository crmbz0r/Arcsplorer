# Changelog

Each release takes its text from its section here. A section starts with
`## [version]`, the same version as in `Cargo.toml` and the tag (`v0.1.0`).

## [0.2.0] - 2026-12-31

- `.psk`, `.phy`, `.col`, `.anm` and `.pmat` files are shown and can be changed as a tree of
  named values; values that decide the layout stay fixed.
- Sounds (`.ogg`, `.opus`) play in the preview, with pause, stop, a bar to jump and a volume
  slider that holds for all sounds (half at first).
- A right-click turns a filter chip straight off.
- `.mate` materials can be read and changed in the preview: shader, textures, colours (with a
  colour field), numbers and keywords. Untouched values keep their exact bytes.
- "Edit text" in the preview: change .ks scripts and other text files in place, written back
  in their own encoding and line breaks. Clicking into the text slides the editor out over
  the file list.
- The RGB wave moves smoothly: its bars are no longer snapped to whole pixels.
- Blue accent colour, matching the new icon; any other colour can be picked in Options.
- An Options window in place of the Options menu: accent colour, RGB wave on or off, text
  size, saving, updates.
- Looks for a new version at the start (can be turned off), "Check now" by hand, and
  "Update now" replaces the program in place and restarts it.
- Its own title bar: menus, title and the RGB wave in one row with the window buttons, so the
  window has a row more room. Drag it to move the window, double-click to maximize.
- A Clear button: a click closes the chosen archive, holding it for 3 seconds closes all.
- Releases are the bare `arcsplorer.exe` instead of a zip, with `README.md` as a download of
  its own.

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
