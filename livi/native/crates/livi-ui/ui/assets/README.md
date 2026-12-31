# OpenP2000 visual assets

## Amber launcher

`ridge.png` is a decorative illustration generated for OpenP2000 on 2026-12-16,
scaled to 768 × 320 for the 1280 × 480 screen. It depicts a winding road
through copper contour lines. It has no connection to navigation or GPS.
The globe, gear and ID6 backdrop below are legacy sources.

The 21 PNGs under `amber/` are original decorative sprites extracted from
the OpenP2000 concept sheets generated on 2026-12-16. The dark theme draws
them behind or beside real controls. The silver
vehicle is generic. No camera picture, sensor readings, controls, text,
phone artwork or credentials are supplied by a screenshot. Live album art
still comes from core. Camera and sensor geometry stays in the reverse model.

## Emblem

`emblem.svg` is OpenP2000's own ring mark (an open ring with a dot in its gap,
the shape of the boot logo) on a dark disc: original OpenP2000 vector artwork
under GPL-3.0-or-later. Home shows it in place of a car ("No car"). No car maker's logo or badge is included in this interface.

## Phone logos, Home's picture and the font

Home's entries for CarPlay and Android Auto have plain icons here. The
logos themselves are trademarks of Apple Inc. and Google LLC and are not part of
this repository. A build takes them from `local/carplay.png` and
`local/android-auto.png` (60 x 60) if they exist, in the same way the pictures on
Home, `local/home-sedan.png` (650 x 302), `local/home-summer.png` and `local/home-winter.png`
(800 x 372), chosen in Settings > Car > Home picture and Tyres (else those beside this file), and a
font in place of Roboto, every `.ttf` in `local/` (one family, a file for each weight;
the weights the pages use are in `theme.conf`, `local/theme.conf` overrides them),
and icons in place of LIVI's, `local/icons/` (`LOCAL_ICONS` in `build.rs`);
and the picture of CarPlay's button back to the car, `local/carplay-icon-120.png`,
`-180` and `-256` (all three, livi-core-proto's `build.rs`; else the ring in its `res/`);
that directory is ignored by git. Images built with them are not for publishing.

## Home pictures

OpenAI Codex generated these pictures with OpenAI ImageGen on 2026-12-31.
Both cars are fictional designs of no real make or model. The transparent
8-bit RGBA pictures are `home-sedan.png` (650 × 302), `home-summer.png`
and `home-winter.png` (both 800 × 372). Only the wheel faces change
between the two sports car pictures.

### Sedan prompt

Wide 2:1 transparent RGBA cutout for an automotive display. One whole original
fictional sporty four-door executive sedan with two distinctly separate doors
and handles visible on near side and a short trunk. Front left three-quarter
view, nose to left, camera at headlamp height, long side visible, natural
telephoto perspective. Photorealistic premium studio CGI, deep graphite
metallic grey paint, sculpted broad silver softbox reflections along bonnet,
roof and shoulders, readable midtones, dark glass, white headlights lit with
simple plain slim lenses. Clean unbranded nose, single low horizontal air
intake, absolutely no logos, badges, plate, lettering, brand signatures or
colour accents. Straight wheels with simple silver open five spokes and plain
hubs. Centered at 90% width with clear margins. Transparent everywhere outside
the vehicle including under it, no floor or backdrop, only a very soft short
fading contact shadow.

### Sports car prompts

For summer, the same prompt replaced “sporty four-door executive sedan
with two distinctly separate doors and handles visible on near side and a
short trunk” with “low sleek two-door fastback sports coupe with arched
fenders and a smoothly curved roof”. The winter edit used the summer
render and this prompt:

Change only the two visible wheel rims to winter wheels with many closely
spaced thin straight silver radial spokes, blank hubs. Keep every other pixel
identical, same tyre sizes, body, position, highlights and framing. Preserve
transparent background.

### History

Thomas Hack provided the original generated summer and winter pictures
on 2026-12-24. Those versions were scaled to 400 × 186. The original
sedan was an OpenP2000 vector placeholder.

## Rendered illustrations

The following transparent PNGs were created with the built-in imagegen tool on
2026-10-31 for this interface. They are decorative artwork, not vehicle telemetry
or a live map. Original outputs remain in the local generated-images directory;
project copies are self-contained here.

- `id6-globe.png`: metallic navigation standby globe with an orange pointer.
- `id6-gear.png`: beveled brushed-aluminum settings cogwheel.

Generation prompts:

### Navigation globe

A single navigation globe icon, a detailed three-dimensional Earth globe in
muted blue-grey oceans and realistic metallic silver continent outlines. Europe
and Africa centered, accurate recognizable continents. Slightly elevated front
view, silver latitude and longitude grid gently wrapping the globe, realistic
soft reflections on brushed metal. A curved brushed aluminum orbit ring supports
the lower hemisphere; a small orange-red triangular navigation pointer is in
front at the bottom. BMW NBT Evo ID6 era OEM infotainment graphical style,
sophisticated subtle 3D shading, not cartoon and not a flat vector. Isolated on
actual transparent background, square canvas. Whole globe fully visible with
comfortable margin. No labels, words, location pins or UI frame. Intended as a
260-pixel decorative navigation standby icon on a black display.

### Settings gear

A single solid eight-tooth cogwheel icon rendered in BMW NBT Evo ID6 era OEM
infotainment 3D graphics style. Brushed satin silver aluminum with beveled edges,
visible dark extruded sidewall to lower-right, large round center hole. Nearly
front-facing with subtle perspective so the metal bevel catches light; soft
upper-left illumination and restrained cool grey reflections. Sophisticated
realistic rendered material, not cartoon, not flat vector, no chrome mirror
glare. Actual transparent background, square canvas, fully visible gear centered
with margin. No words, numbers, badges, UI frame or other objects. Intended as a
200-pixel settings icon on a black display.

## Native vector artwork

`id6-backdrop.svg`, `id6-note.svg`, `id6-flag.svg` and `emblem.svg` are original OpenP2000 vector artwork under
GPL-3.0-or-later. UI fonts and small category icons continue to use the existing
bundled LIVI assets. No proprietary BMW font or map dataset is included.
