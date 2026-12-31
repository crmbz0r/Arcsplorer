# How the original works

Read from EngSybarisArcEditor.exe (Delphi, 32-bit) with Ghidra. Addresses are the
functions' start addresses. "Archives" means confirmed on real game archives.

| What | Value | Source |
|---|---|---|
| Header | 20 bytes compared as a whole: `warc` FF AA 45 F1, 1000, 4, 2 | 0x69c300, data 0x781cbc |
| Quick check before opening | first 4 bytes are `warc` | 0x69be84 |
| Data length, start of data | i64 at 20, data at 28 | 0x69c7a4 |
| Chunks | { u32 type, i64 length } until the end; 0, 1 and 3 are used | 0x69c7e0 |
| Folder record, reading | 0x20, 0x10, hash, folders, files, depth, unused | 0x69bbb0 |
| Folder record, writing | 0x20, 0x10, hash, counts, then 0 | 0x69e614 |
| Folder tree, writing | children are written first to find their offsets | 0x69e76c |
| Order of file data | subfolders first, then the folder's own files | 0x69db74 |
| File offset | position minus start of data | 0x69d604 |
| Untouched files | copied as they are | 0x69d604 |
| Hash | FNV-1a 64, basis cbf29ce484222325, low half ^= high half | 0x69cfa0 |
| Hash input | two encodings of the name | 0x69d008, 0x69d070 |
| Block, reading | method, 0, raw size, stored size; 1 = zlib | 0x69cbd4 |
| Block, writing | "stored" writes 0, 0, size, size, data | 0x69da18 |
| Name table | { u64 hash, string } | 0x69ca48 |
| .tex, writing | > 1010: areas; >= 1010: width, height, format 5 | 0x6a8a30 |
| .tex pixel formats 10 and 12 | raw DXT1 and DXT5 data | archives |
| Protected updates (`warp`) | not opened by the original; key from the first 2048 bytes of the base | COM3D2.Toolkit, WarpArc.cs and WarpEncryption.cs; archives |
| Colour names of presets | EYE_L, EYE_R, HAIR, EYE_BROW, UNDER_HAIR, SKIN, NIPPLE, HAIR_OUTLINE, SKIN_OUTLINE, EYE_WHITE | text at 0x6a79e8 |
| Checksum of file names in presets | h * 31 + c, lowercase | 77,251 entries of real presets |
| What the game packs | .ks and .menu; everything else is stored | archives |
| .nei tables, encryption | AES-128-CBC, key `AA C9 D2 35 22 87 20 F2 40 C5 61 7C 01 DF 66 54`; the file ends in 5 bytes: padding length ^ seed[0], then a 4-byte seed; IV made from the seed like `warp` (xorshift from 075BCD15, 159A55E5, 1F123BB5, seed ^ BFBFBFBF); the cipher text is padded with zeros to 16 bytes | MeidoSerialization, serialization/common/nei/nei.go (BSD-3, after CM3D2.Toolkit); 2,453 tables of COM3D2 and CM3D2 |
| .nei tables, layout | `wsv` FF, u32 columns, u32 rows, then per cell (row by row) u32 offset and u32 length into the text that follows; each non-empty cell is its text and a 0 byte (length counts it), empty cells are 0, 0 | the same; all 2,453 rebuilt and re-encrypted byte for byte with the seed they carry |
| .mate materials | header and properties as in the README; COM3D2 and CM3D2 use only tex, col and f | MeidoSerialization, serialization/COM3D2/mate.go; 63,031 materials of COM3D2, CM3D2 and mods byte for byte, one damaged mod file not read |
| .pmat, .psk, .phy, .col, .anm | described once in `src/schema.rs` and used both ways; .pmat may end before the shader, .anm before the bust flags; .phy partial mode 1 adds a list of bone values | MeidoSerialization (pmat.go, psk.go, phy.go, col.go, anm.go); 115,879 files of COM3D2, CM3D2 and mods byte for byte (98,617 .anm, 16,266 .pmat, 284 .psk, 328 .phy, 288 .col); one cut-off mod .phy not read |
| .nei text | Shift-JIS in COM3D2 and CM3D2 (all 2,453); the library says KCES games write UTF-8, not seen here (no .nei in the CRC 3D 3 and CR EditSystem archives) | MeidoSerialization; archives |

## Tools of the original and what became of them

| Original | Arcsplorer |
|---|---|
| Arc tab | Arc tab |
| Menu tab: items by category, search by file or item name | Menu tab, with icons; one search for both |
| MENU Editor: name, category, description, commands, "sync" boxes | in the preview pane; repeats are kept in step by themselves |
| Tex Editor: replace the picture (PNG, pixel format 5), save it | buttons above the texture |
| Create Arc | "Pack into an .arc" for folders, "New archive" |
| Preset tab: parts, files, values, colours; official, mod and missing items in different colours | Preset tab, with pictures; the same in the preview pane |
| NEI Editor | not yet; the format is known (see the table above) |
| Pose Editor, MOD Editor | left out, agreed with the person |

## Choices of Arcsplorer, not taken from the original

Search delay 60 ms, base text 15 px, undo of 30 steps, preview limits (hex 4 KB, text
2 MB, pictures shown at up to 2048 px), imports above 256 MB wait in a temporary file.
