# Arcsplorer

A fast browser and editor for the `.arc` archives of KISS games (CM3D2, COM3D2,
COM3D2.5). One Windows program, written in Rust with egui.

<p align="center">
  <img src="docs/screenshots/search.png" alt="Arcsplorer: searching inside scripts, the place found marked in the preview" width="860">
</p>

- Opens single archives or scans whole game folders. Only the tables at the end of
  each archive are read; nothing is unpacked to disk.
- Searches all files of all open archives while you type.
- Exports, imports, replaces, renames and deletes many files at once. Every change
  stays in memory until you save.
- Browses all clothing and other items by category, with icons (the Menu tab), and edits
  `.menu` files.
- Shows all presets with their pictures (the Preset tab), tells which of their items are
  official, from a mod or missing, and changes items, body values and colours. Works for
  presets of COM3D2 and of CR EditSystem (there: items and body values).
- Opens folders with loose files, such as the game's Mod folder, like archives.
- Saves textures as PNG and puts new pictures into them.
- Shows models in 3D, textures, pictures, scripts and the head of the game's binary files.
- Shows and edits `.mate` materials in the preview: shader, textures, colours, numbers and
  keywords; read and written back byte for byte (checked on 63,000 materials of COM3D2,
  CM3D2 and mods).
- Shows and edits `.psk`, `.phy`, `.col`, `.anm` and `.pmat` files as a tree of named
  values (skirt and hair physics, colliders, animations, render order).
- Plays `.ogg` (Vorbis) and `.opus` sounds in the preview.
- Edits scripts and other text files right in the preview ("Edit text"); they are written
  back in their own encoding (Shift-JIS, UTF-8, UTF-16) and with their own line breaks.
- Help window (F1) with a page per tab, and a welcome card on the first start. The
  animated RGB wave in the menu bar can be turned off in the Options window, where the
  accent colour is chosen too (blue at first, like the icon).
- Looks for a new version on GitHub at the start (can be turned off) and updates itself in
  place with "Update now".

## Download

Get `arcsplorer.exe` from the [**Releases**](https://github.com/crmbz0r/Arcsplorer/releases)
page and run it from any folder; there is no installer. It needs Windows 10 or 11 (64-bit).
Later versions can be installed from within the program (Options, Updates).

> The exe is not code-signed, so Windows SmartScreen may warn the first time ("More info",
> then "Run anyway"). You can also build it yourself, see below.

## Screenshots

<table>
  <tr>
    <td><img src="docs/screenshots/text-editor.png" alt="Text editor"><br><sub>Editing a script right in the preview, in its own encoding</sub></td>
    <td><img src="docs/screenshots/material.png" alt="Material editor"><br><sub>A .mate material: shader, textures, colours and numbers</sub></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/physics.png" alt="Physics file as a tree"><br><sub>Hair physics (.phy) as a tree of named values</sub></td>
    <td><img src="docs/screenshots/help.png" alt="Help window"><br><sub>Built-in Help (F1) with a page for every tab</sub></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/options.png" alt="Options"><br><sub>Options: accent colour, RGB wave, saving, updates</sub></td>
    <td></td>
  </tr>
</table>

The archive and files in the screenshots are made up.

## Build and run

    cargo build --release        the program is target/release/arcsplorer.exe
    cargo test                   format, search, texture and selection tests

    arcsplorer.exe [files or folders...] [--search "ext:tex body"] [--select]
    arcsplorer.exe [files or folders...] --items         starts with the Menu tab
    arcsplorer.exe [files or folders...] --presets       starts with the Preset tab
    arcsplorer.exe --screenshot picture.png     draws 120 frames, saves a picture, exits

`cargo run --release --example verify -- <folder>` reads every archive below a
folder, rebuilds its tables in memory and compares them with the original bytes.
It changes nothing.

## Search

| Query | Meaning |
|---|---|
| `body tex` | both words, anywhere in the path or name |
| `ext:tex,menu` | one of these extensions (the chips below the bar do the same) |
| `name:` `path:` `arc:` | only in the file name, the folder, the archive name |
| `size:>1m` `size:<4k` | by unpacked size |
| `is:crc` | made for the new body, same as the CRC / GP003 button |
| `ver:2104` `ver:>2100` | by format version of `.menu`, `.model` and `.mate` files |
| `text:ひとつ落とす` `text:"one light"` | inside the text of `.ks`, `.txt`, `.csv`, `.tsv`, `.json`, `.xml` and `.ini` files (UTF-8, Shift-JIS or UTF-16); the first search reads them, later ones are quick |
| `-word` `-ext:ogg` | leave these out |
| `"two words"` | with the space |

The buttons at the right end of the search bar say where plain words are looked for:
`NAME` (file name), `PATH` (folder and name), `ARC` (archive name), `TXT` (inside text
files, like `text:`) and `" "` (every part as a whole, spaces and all). With several on, a
word may be in any of them; split the search with `|` and every button that is on takes
one part, from left to right: with `PATH` and `TXT`, `c3_rs | 灯りを` finds `c3_rs` in the
path and `灯りを` inside the file. `-` in front of a word or part leaves it out. When the
parts and buttons don't add up, the buttons turn red. Typed filters work next to them.

The Menu and Preset tabs have their own buttons, used the same way. Menu: `ITEM` (the item
name the game shows), `FILE` (the .menu file name), `DESC` (the description) and `USES`
(every file the menu names: models, textures, materials, other menus). Preset: `FILE` and
`WEARS` (the .menu and .mod files the preset puts on).

In the text preview, what was searched for inside the file is marked; it opens at the first
place, and the arrows (or F3, Shift+F3) go from place to place.

The CRC / GP003 filter takes files with `crc_`, `crx_`, `gp03` or `gp003` in the path or
archive name, and menus, models and materials with a format version above 2100, whatever
they are called.

In the Menu tab plain words also search the item names.

## Loose files

"Mod folder" opens a folder of loose files; scanning a game folder brings its `Mod`
and `Preset` folders along. Save then writes the changed and new files to their place in that folder, each with
one rename, and nothing else. Files in a folder can't be renamed or deleted from here.
"Pack into an .arc" in the folder's menu turns it into an archive.

## Saving

Save writes `<name>.arc.tmp` next to the archive, reads it back to compare its file
list, and then swaps it in with one rename. If anything goes wrong, or the archive was
changed by another program since it was opened, the file on disk stays as it was.
Untouched files are copied as they are, never packed again. "Keep the previous version
as .bak" is in the Options window and off by default.

New files are packed with zlib by the rule under Options. *Automatic* packs scripts,
menus and plain text (`.ks .menu .txt .csv .tsv .json .xml .ini .manifest .meta`) and
stores everything else, such as `.ogg` and `.png`. The game's own archives also pack
`.ks` and `.menu` only.

## The .arc format

All numbers are little-endian.

### Header and data

| Position | Content |
|---|---|
| 0 | `warc` `FF AA 45 F1` |
| 8 | u32 1000, u32 4, u32 2 (version; other values are accepted, shown and kept) |
| 20 | i64 length of the data |
| 28 | the data: one encoded block per file |
| 28 + length | chunks until the end of the file: { u32 type, i64 length, bytes } |

Chunk 0 is the folder tree keyed by UTF-16 hashes, chunk 1 the same tree keyed by UTF-8
hashes, chunk 3 the name table. Unknown types are kept and written back.

### Folder record

    u32 0x20, u32 0x10, u64 hash, i32 folders, i32 files, i32 depth, u32 unused
    folders x { u64 hash, i64 offset from the start of THIS record }
    files   x { u64 hash, i64 offset of its block from the start of the data }
    depth   x u64 hash of the folders above, from the root down to the parent

The root is at position 0 and has depth 0. Each record is followed by the records of
its folders, one subtree after the other. Both lists are sorted by hash.

### Name hash

For a single path component: lower A-Z only, take the UTF-16LE (chunk 0) or UTF-8
(chunk 1) bytes, FNV-1a 64 (basis `cbf29ce484222325`, prime `100000001b3`), then replace
the low half by `low ^ high`. The root's name is empty.

### Encoded block

    u32 method (0 stored, 1 zlib), u32 0, u32 raw size
    if raw size > 0: u32 stored size, bytes

An empty file is 12 bytes with method 0.

### Name table

One encoded block. Unpacked: { u64 UTF-16 hash, i32 length, length x UTF-16LE } sorted by
hash, one entry per name. A hash without a name is shown as `#0123456789abcdef`.

### What real archives do differently

Found by reading 7,875 archives of CM3D2 and COM3D2:

- **`warp` archives** are updates whose start is encrypted; see below.
- The **unused field** of folder records often holds leftover bytes, different in
  chunks 0 and 1. It is kept.
- The **data order** isn't always tree order. Untouched files keep the order they have;
  new files follow. If the archive was in tree order (subfolders first, then the
  folder's own files, as the original writes it), all of it stays in tree order.
- The **root's empty name** is missing from the game's name tables. The table is reused as
  it is while the set of names is unchanged, and otherwise written with the empty name.
- Some empty files are followed by **4 stray bytes**, which are kept.

### warp: protected updates

    "warp", u32 1000
    u32 length, encrypted name of the archive it belongs to (the base)
    u64 length of the ordinary archive inside
    u32 length, encrypted first 64 KB of the ordinary archive
    the rest of it, as it is

An encrypted part is AES-128-CBC data followed by 5 bytes that give the IV. The name has
a fixed key; the key for the archive is made from the CRC-32 of the first 2048 bytes of
the base. So an update opens only together with the right version of its base. Learned
from COM3D2.Toolkit; the code in `src/warp.rs` is our own. Of 1,536 real updates 937 open,
570 have no base on the test computer and 29 a base with other contents.

- The base is looked for in the same folder, in the GameData folders next to it, in the
  installed games and among everything that was scanned. A list of the updates that stay
  locked, and what they need, is at the bottom of the left pane.
- A protected update is never overwritten: saving makes an ordinary archive under a new
  name. Whether the game loads that in place of the update has not been tried.
- Changing a base locks its updates for the game too. Arcsplorer asks before it
  overwrites an archive that an update in the same game needs.

### .tex

    string "CM3D2_TEX", i32 version, string path
    version >= 1011: i32 count, count x 4 floats (atlas areas)
    version >= 1010: i32 width, i32 height, i32 pixel format
    i32 length, bytes

A string has its length in front as a 7-bit encoded number. The data is a PNG or JPEG
file, or raw DXT1 (10) / DXT5 (12) blocks starting with the bottom row.

### .menu

    string "CM3D2_MENU", i32 version, string file name, string item name,
    string category, string description (line breaks as 《改行》)
    i32 length, then commands { u8 count, count x string } until a count of 0

The commands `name`, `category` and `setumei` repeat the fields above; the editor changes
both when they were the same. `icons` names the icon's texture. All 37,040 menus of the first
test and all 56,833 of a large Mod folder read correctly, and the game's own ones are written back byte for byte. Some mods have
left-overs behind the end; these are dropped when such a file is edited.

### .mate

`CM3D2_MATERIAL`, i32 version, name, then the material: name, shader name, shader file and
properties until the string `end`. Each property is its type, its name and a value: `tex`
(`tex2d` or `cube`: texture name, path, offset x y, scale x y; `texRT`: two strings; `null`),
`col` and `vec` (four f32), `f` and `range` (one f32), `tex_offset` and `tex_scale` (two f32),
`keyword` (i32 count, then keyword and a bool byte). Strings carry a 7-bit encoded length.
Some mods leave bytes after `end`; they are kept. Read and written back byte for byte on all
19,802 materials of COM3D2, 19,422 of CM3D2 and 23,807 of a Mod folder; one damaged mod file
(a texture with no name or path) is shown as bytes. Layout after MeidoSerialization's mate.go.

### .preset

    string "CM3D2_PRESET", i32 version, i32 kind (0 clothes, 1 body, 2 both)
    i32 length, PNG picture
    string "CM3D2_MPROP_LIST", i32 version, i32 count, then per part:
        version >= 4: string name
        string "CM3D2_MPROP", i32 version, i32 number, string name, i32 type, i32 default,
        i32 value, version >= 101: i32 value again, i32, string file, i32 checksum, u8,
        i32 max, i32 min, version >= 200: lists that aren't read
    string "CM3D2_MULTI_COL", i32 version, i32 count, then per colour:
        version >= 1200 (mostly): string name; u8 used, 9 x i32
    the rest

The checksum is h = h * 31 + c over the UTF-16 characters of the lowercase file name.
Changes are cut into the original bytes; whatever isn't listed stays as it is. Checked on
661 real presets: writing every field with its own value reproduces each file exactly.

Presets of CR EditSystem are a container with a picture and MessagePack data packed with
LZ4 (`src/kces.rs`, learned from the person's crc3d3_save_tool). All 3,750
entries with files in 46 real presets agree with that tool.

Items and body values can be changed. Next to each file name the game keeps its hash twice
(64-bit FNV-1a of the lowercase UTF-8 name, 0 for no file); colours and other details saved
for an item carry the same hash and are dropped by the game when it no longer matches. The
container has no checksum. On saving, only the changed fields are replaced, the maid data
and the index are packed again, and the result is read back. With copies of the 46 presets
that tool saw the changes made and no others. Loading them in the game is untested, and the
picture stays the old one.

### .model

    string "CM3D2_MESH", i32 version, string name, string base bone, i32 bones
    version >= 2104: string shadow mode
    bones x { string name, u8 }, bones x i32 parent
    bones x { 3 floats place, 4 floats turn, version >= 2001: u8, if set 3 floats scale }
    i32 vertices, i32 parts, i32 used bones
    used bones x string, used bones x 16 floats (bind pose)
    version >= 2101: 7 x u8, one per additional set of uv coordinates
    vertices x { place, normal, uv, 2 floats per additional set }
    i32 count, count x 4 floats (tangents)
    vertices x { 4 x u16 used bone, 4 floats weight }
    parts x { i32 count, count x u16 }
    i32 materials, each: string name, string shader, string file,
        2103 and later, and some of 2102: u8, if set 1 float (draw order); then until "end":
        "tex" slot, "null" | "tex2d" name, path, 4 floats | "texRT" 2 strings
        "col" | "vec" slot, 4 floats      "f" | "range" slot, float
        "keyword" slot, i32 count, count x { string, u8 }

Shape keys follow after that and aren't read. Checked on 10,222 real models of the
versions 1000 to 2104, and on the models of COM3D2.5. The 3D view shows a model in its rest pose with the main texture
of each material. Textures are looked up in the open archives, and for CM3D2's
`model_x.arc` also in the `texture_x.arc` next to it.

## Where things are

`src/arc.rs` format, `src/search.rs` index and queries, `src/transfer.rs` export and
import, `src/preview.rs`, `src/tex.rs` and `src/model.rs` previews, `src/menu.rs` menus and items, `src/preset.rs` and `src/kces.rs` presets, `src/warp.rs` protected updates, `src/ui/` the window,
`MECHANICS.md` what was read from the original program.
