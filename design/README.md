# Design data

| Path | What it is |
|---|---|
| `tokens.toml` | Colours (also those of a drawn battery), type, spacing, corners, elevation, motion and sizes. The only source: `ui/kit/build.rs` generates `kit::tokens` from it. What draws nothing is written `gpui::rgba(0)`, and only so; every other colour in the code is found by `ui/gallery/tests/colours.rs`. |
| `icons/sign/` | Line signs on a 24-unit grid (`left`, `right` and `enter`: 12), stroke 2, for settings and actions. Drawn in the colour of the text beside them. |
| `icons/art/` | Flat coloured pictures on a 32-unit grid, for things. Drawn as they are. `bud-right` is `bud` mirrored, because GPUI cannot mirror a picture; `blades` is the large fan of the design's gauges, on a grid of its own. |
| `font/` | Roboto Flex and its licence. |

A file name becomes a Rust name: `icons/sign/n-off.svg` is `Sign::NOff`.

**Only tokens, kit styling and icons belong here.** The design they come from is
kept outside the repository because its pages were drawn with real data. Never
copy a page, a picture of a page, or any text from it.

## Where the parts come from

### Font

`font/RobotoFlex.ttf` is Roboto Flex 3.200. Licence: SIL Open Font License 1.1, in
`font/OFL.txt`, which says "Copyright 2011 The Roboto Flex Project Authors
(https://github.com/googlefonts/roboto-flex)". The name table of the font itself
says "Copyright 2017 The Roboto Flex Project Authors
(https://github.com/TypeNetwork/Roboto-Flex)". The licence reserves no
font name. The file is byte for byte the one nixpkgs packages as `roboto-flex`
3.200 (SHA-256 `a55c1e67…195825e`). "Roboto" is a trademark of Google.

The files `RobotoFlex-400.ttf` to `RobotoFlex-650.ttf` are fixed weights cut from it
by `font/instances.sh`, because GPUI ignores the weights inside a variable font.
`RobotoFlex-530-large.ttf` has the letters as the font draws them for a size of 116
pixels, for figures as large as a clock.

### Icons

The design folder does not say who drew its icons, so this is what a comparison
could establish. On 31 December 2026 every icon was compared, as geometry, with
17,597 icons of Lucide 1.97.0, Tabler 3.65.0, Feather 4.29.2, Heroicons 2.2.0,
Phosphor 2.1.1 and Iconoir 7.12.2.

| Icons | Finding |
|---|---|
| `arrow`, `cross`, `up`, `down`, `plus`, `minus` | The same lines as Lucide (ISC licence) and Tabler (MIT licence). They are two or three straight strokes each. |
| `enter` | Drawn for this repository, under its licence. Roboto Flex has no such character. |
| `playing` | `play`, filled. |
| `back30`, `on30`, `bar`, `film`, `book`, `sound`, `blip`, `disc`, `aim`, `go`, `sound-to`, `dead`; the pictures `film`, `podcast`, `book` | Drawn for this repository for the Media panel, under its licence. They were not part of the comparison. |
| The signs `turn`, `to-now`, `compass`, `find-again`, `sky`, `snow`, `feels`, `wind`, `rain`, `lowest`; the pictures `sun`, `moon` and all that begin with `sky-` | Drawn in the design of the Time and weather panel. They were not part of the comparison. |
| The signs `mic-off`, `here`, `use-mic`, `way`, `level`, `quieter`, `louder`, `music-back`, `ear`, `follow`, `no-sound`; the pictures `mic`, `bud-mic`, `monitor`, `jack`, `cards`, `speech`, `bell` | Drawn in the design of the Audio panel. They were not part of the comparison. Its pictures of programs that look like the marks of companies were left out: a program is shown by what it does. |
| The signs `auto`, `calibrate`, `cell`, `charge-full`, `critical`, `cup`, `days`, `fast`, `flake`, `hash`, `health`, `levels`, `linked`, `look`, `low`, `ranks`, `scales`, `shield-off`, `sleep-both`, `stops`, `trickle`; the pictures `balanced`, `hibernate`, `padlock`, `performance`, `saver`, `suspend` | Drawn in the design of the Battery panel. They were not part of the comparison. |
| All others | No copy of an icon in those six sets. The nearest ones show the same subject with other lines. |

**Origin of the icons in the last three lines of the table:** the owner confirmed on
31 December 2026 that they were drawn for this design. They are published under
this repository's licence. Material Symbols was not compared: its icons are filled
outlines, not strokes, so the method does not apply.
