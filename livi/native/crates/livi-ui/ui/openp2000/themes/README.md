# Themes

A theme is how OpenP2000's pages look. What they do, and in which order the knob goes through them, is
the same code for all. The driver chooses one on Settings > Screen > Theme; until then it is the one in
the car's profile (`openp2000-cars`, `look`).

| Theme | For | By |
| --- | --- | --- |
| `amber` | every screen; the BMW's default | OpenP2000 |
| `flat` | every screen; the PCM 3.0's default | Thomas Hack |
| `arc` | 1280x480 | Rob (rlcodi) |
| `arc-modern` | 1280x480 | OpenP2000, on Rob's `arc`: its parts and order, other pictures and light |

## How it works

- `../style.slint` is the list of what a theme decides: how rows are marked, corners, sizes, whether
  lists have arrows, lines and pictures, and which form Home, the header and the levels have.
- `NAME/style.slint` fills that in for one theme.
- The pages ask for a value, `Theme.style.arrows`, and never for a theme's name. So a new theme needs no
  change in them.
- `../parts.slint` picks between whole parts (Home, a question, the setup, the left side), for a theme
  that draws its own. They have the same properties and callbacks, so the program does not notice.
- `../pieces.slint` does the same for small parts (a header's band, the clock's box, a level's dial).
  These two are the only shared screens that know a theme; a unit test fails if another one names one.
- What the car has is not the theme's: `Ui.touch` says whether there is a touch panel.
- A build for one car (`OPENP2000_BUILD_CAR`, set by the release build) has only the baked pictures of
  themes that fit its screen.
- `openp2000-cars/src/look.rs` has what the program must know: the name, the colours, the screen sizes it
  is drawn for, and whether pages start on their first row.

## A new theme

1. A folder here with `style.slint`. Begin with a copy of the one that is nearest.
2. Its name in `all.slint` and in `openp2000-cars/src/look.rs`; the compiler then names the one other
   place (`openp2000-ui/src/display/look.rs`).
3. Only if values are not enough: parts of its own in the folder, chosen in `../parts.slint`. If a page
   needs to know something new, add a value to `Style` and give every theme one. Do not ask for the name.
4. Pictures: a script that draws them (`openp2000-ui/art/arc.py` and `arc_modern.py` are examples), their SVGs in
   `ui/assets/NAME`, a line each in `art.rs` and in `openp2000-ui/art/svg-sources.sha256`, then
   `sh platform/p2000/build.sh art`.

Draw everything yourself. No pictures, icons, fonts or lettering of a car maker, and no maker's or
system's name as the theme's name.

## Checks

`openp2000-ui --check` goes through every page. With `OPENP2000_THEME=NAME` it does so in that theme.
Without it, it also changes between all themes of the screen and looks for anything left over.

A change to the framework must leave the other themes' pictures as they were, to the pixel: run the check
before and after for each screen size and compare the PNG files.

What a theme costs: `python3 native/crates/openp2000-ui/tools/theme-cost.py BINARY` counts the pixels drawn anew for each step of
the knob. The unit's processor draws them all itself.
