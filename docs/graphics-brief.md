# Brief: the car on Home

For whoever, or whatever, draws the pictures. Branch: `claude/unified-ui-strategy-c1e2c8`.

Home shows a car above the bar at the bottom. The driver chooses it in Settings > Car > Home picture.
**Done on 2026-12-31**: all three pictures below are in place (`ui/assets/README.md` says how they were made).
This stays as the brief for a replacement.

| File, in `livi/native/crates/livi-ui/ui/assets/` | What | Size |
| --- | --- | --- |
| `home-sedan.png`  | a sporty four-door sedan, the default for the BMW | exactly 650 x 302 |
| `home-summer.png` | the sports car on summer wheels | exactly 800 x 372 |
| `home-winter.png` | the same picture, only the wheels differ | exactly 800 x 372 |

## What every picture must be

- **PNG with a transparent background** (RGBA, 8 bit). The interface has a black look and a light
  day look (#ecebe9), so no black or white box around the car, and no hard edge where a shadow ends.
- **No badge, no lettering, no number plate, and nothing that only one maker has**: no kidney grille,
  no crest, no familiar lamp or wheel design. It should suit a BMW without being one. No copies of
  photographs or of a maker's own pictures.
- One car, whole, seen from the front left, about three quarters, nose to the left, at the height of its
  lamps: the view of the present `home-winter.png`.
- Dark grey or black paint in a dark studio, with a clear light edge along the roof, the shoulder and the
  bonnet. On black the outline must still be seen; on the light look the car must not turn into a blot.
- Lamps on, white. No other strong colour: the interface adds amber on the BMW and red on the Porsche.
- The car fills about 90 % of the width. The wheels stand about 8 % above the lower edge, with a soft
  shadow below them that ends before every edge. The upper 10 % is empty.
- It is also shown 330 pixels wide, so no fine detail that only the large size carries.
- At most 200 KB: it is decoded while the unit starts.

## Handing them over

1. Replace the files under the same names. Nothing in the code changes for `home-sedan.png`.
2. In `ui/assets/README.md` replace what is said on the picture: the tool, the date, the prompt, and that it
   is a generated picture of no real car.
3. Keep Thomas Hack's credit for the first sports car pictures in that file's history.
4. Look at it: the simulator (`docs/BUILDING.md`) at 1280x480, 800x480, 640x240 and 400x240, dark and light.
5. Commit with `git commit -s`.
