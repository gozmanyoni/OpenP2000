# OpenP2000 drive recorder · A / Classic instrument

Artwork only. Use A throughout, including its white cursor, continuous amber trace and shaded area. All data are illustrative. Authoritative inputs are [DESIGN-SPEC.md](../../kernel-boot/k612/research/drive-recorder/DESIGN-SPEC.md) and the five [mockups](../../kernel-boot/k612/research/drive-recorder/mockups/). No feature code, patch, build or hardware interaction is part of this handoff.

## Asset map

All paths below are relative to this folder. Braces expand to separate files. PNG dimensions are width × height in pixels. The generated [inventory](FILES.tsv) gives individual names, dimensions and byte sizes, including the source files. HANDOFF.md is this guide and FILES.tsv is its index.

| Files | Size | Use |
|---|---|---|
| panel/{ready,timing,best,result,not-counted,no-car-data}.png | 384×480 | Full fourth-page references in the same order as the state table below |
| panel/{ready,timing,best,result,not-counted,no-car-data}-still.png | 384×480 RGBA | Static layers, one per state. Identical by design. Ship one and alias all six. |
| screens/{drives,one-drive,timers}.png | 1280×480 | Night references for the rotary list, selected drive and timer history |
| screens/{drives,one-drive,timers}-day.png | 1280×480 | Corresponding daytime references |
| screens/{drives,timers}-empty.png | 1280×480 | No recorded drives, or only the selected timer has no result |
| screens/{drives,one-drive}-summary.png | 1280×480 | Curve expired, six figures retained |
| phone/{replay,loading,partial,delete}.png | 390×844 | Touch layout, fetching, partial fetch warning and deletion warning |
| phone/replay.svg | 390×844 viewBox | Self-contained illustration. Default replay, fragments #loading, #partial and #delete select the other states. Copy only needed artwork inline. |
| icons/stopwatch-{512,96}.png | 512² and 96² RGBA | Hero master and actual-size export |
| icons/{rolling-start,quarter-mile,best-run,standing-start,road,g-force}-{512,46}.png | 512² and 46² RGBA | Six masters and six actual-size exports. First three are baked into the rows. Remaining three are standalone requested assets, with no extra placements added to the fixed screens. |
| style.png | 960×570 | F, scaled visual reference for palette, typography, spacing, focus and icon family |
| directions/{a,b}/panel-best.png | 384×480 | Original comparison only |
| directions/{a,b}/one-drive.png | 1280×480 | Original comparison only |

Ship only necessary stills and icons. No screen captures, design masters, PDF, scripts or fonts belong in the image. PNGs are 8-bit sRGB with straight alpha where applicable. A panel still already carries 237/255 background alpha. Composite it once over video with opaque foreground. Do not attenuate the whole instrument a second time. The preview shows the dark nominal surface.

## Drawing conventions

All rectangles below use **x, y, width, height** from the upper left. Coordinates specify clear/redraw allocations, not tight glyph bounds. Baselines are absolute unless given as offsets. Type notation is Roboto px/weight. Use tabular numerals, fixed right edges or decimal anchors, fixed baselines and no proportional digit substitution. Use local Roboto if present on the phone with system sans fallback. Never download fonts. One decimal on times in seconds. Keep the example clock formats. Keep units attached to their number.

| Role | Night | Day |
|---|---|---|
| Canvas / primary | #000000 / #F3F1ED | #ECEBEA / #111111 |
| Secondary / unit | #A8A8AA / #C5C4C3 | #505154 / #363639 |
| Focus accent / left fade | #FF922F / #5E3511 | #AE441D / #E4BC9F |
| Dormant bar / rule | #535457 / #303234 | #77787B / #BABABB |
| Plot shade, top to bottom | #5E3511 to #100803 | #E1B79E to #ECEBEA |

Panel stays #080A0E at 93%, accent #FF9A3C, dormant marks #777A82, lines #36393E. Rules are 1 px approximating #A7ABB2 at 29% on each static surface. Red #EC3A2E is warning-only. Phone plots use #151517, guide #27272A, reticle #404045 and blue #4DA3FF for oil. Use hard edges and straight gradients. No moving translucent layer on car screens. Cache the drive path and shade when selection changes. Restore only the old cursor area and redraw the new one. Focus can snap or change within 96 ms. No loops, blur or live shadows.

## A · panel

Use local coordinates on either edge, x offset 0 or 896 without mirroring. Header Timers at 24,42 baseline 26/500. Four marks at (273+23i,30,10,5), fourth width 18 and amber. Rules at x24, width336, y62,246,324,402. Row index i starts at zero. Static icons are already baked.

| Element | Allocation | Paint |
|---|---|---|
| Selected test | 24,72,180,36 | baseline 102, 25/500 amber |
| State | 204,72,156,28 | right 360, baseline 96, 20/500 units or 20/700 amber Best |
| Hero and unit | 24,110,238,98 | 96/700 baseline 193. For one integer digit x55, decimal anchored near x110. Let two digits start at x24 and keep the unit within x262. Unit 27/500 follows by 9 px baseline 192. Dashes x24 or Timing 60/700 x24. |
| Stopwatch | 264,100,96,96 | centre 312,148 |
| Bar | 24,217,336,10 | 36 cells of 7×10 at round(24+9.4i), i=0…35. Restore unlit track before drawing. |
| Row i | 24,246+78i,336,78 | icon 24,262+78i,46,46 |
| Row text | 81,269+78i,135,33 | 23/500 baseline 293+78i |
| Row value | 216,260+78i,120,47 | 41/700 right 336 baseline 297+78i |
| Row unit | 345,274+78i,15,30 | 22/500 baseline 297+78i only with a reading |

| State | Hero / note | Lit | Rows in order, seconds |
|---|---|---|---|
| ready | -- / Ready | 0 | 100-200 11.8, 1/4 mile 12.9, Best 0-100 4.6 |
| timing | Timing, no note | 0 | --, --, Best 0-100 4.6. Freeze the whole page during the run. |
| best | 4.5 s / Best | 36 | 11.8, 12.7, Before 4.6 |
| result | 4.7 s, no note | 34 | 11.8, 12.9, Best 0-100 4.5 |
| not-counted | -- / Not counted | 0 | --, --, Best 0-100 4.6 |
| no-car-data | -- / No car data | 0 | all -- |

Only overlay digits, units, short cached strings and lit segments. Reserve full fill for matching or beating best. The 34-cell example illustrates a slower result. No timing algorithm is implied.

## B · rotary screens

Reserve y0–49 for the existing system bar. Its sample ring is 25,11,26,26, name 68,8,240,32 baseline 33 at 25/400, clock 1132,8,120,32 right aligned baseline 33 at 24/500. Keep the host bar in production. Back chevron 48,77,13,22. Title 85,72,505,39 baseline 99 at 31/500. Rule 19,114,581,1 or width1242 for One drive. The existing warning occupies y12–71. No separate warning layer or critical data there.

### Drives and Timers lists

- Row i at 19,Y,581,58 with Y=125+58i. Six slots, five on Timers. Scroll by row. Fade from left colour to canvas across row. Selected edge 19,Y+2,5,54. Selection also raises label weight and value contrast.
- Label 46,Y+6,370,44 at 26/500 or 700 selected. Value 416,Y+6,144,44 right 560 at 23/400. Both baseline Y+38. Chevron 583,Y+21,10,16. Rule 46,Y+57,554,1.
- Selected title 664,73,560,36 baseline 99, 26/500 accent. Drives mini plot 664,125,560,120, baseline rule 664,250,560,1. Allow 2 px stroke overhang. Empty list replaces both panes with “No drives yet” 46,138,520,44 baseline 172, 30/500.
- Summary replaces mini plot with “Only the summary was kept” 664,158,560,54 centred at x944 baseline 195, 26/500. Leave statistics alone.
- Six figures in row-major order. X=664+194(i mod 3), Y=300+95 floor(i/3). Label X,Y−23,180,28 at 20/400 baseline Y. Number and unit X,Y+6,180,48 at 40/700 and 20/500 baseline Y+44, 7 px gap. Last figure Average.

### One drive

- Speed and km/h labels 46,126,180,30 and 1054,126,180,30 right aligned, baseline 150, 20/400. Plot 46,165,1188,140, horizontal rules at y165,235,305. Path 3 px round joins. Height is normalised to the sample range. Fill from trace to baseline. Start and end 46,315,150,28 and 1084,315,150,28 right aligned, 18/400 baseline 338.
- At fraction u use X=46+1188u, Y=305−140v for normalised reading v. Cursor X−1,160,2,150 and point X−9,Y−9,18,18 with radii 9/7/3 in canvas, primary and accent. Example X701, Y≈232. Value X+15,162,160,36 baseline 190, 26/700. Flip to X−175 at the right boundary. If the line crosses the text, move the label into the clear upper band between the two axis titles.
- Summary message 46,202,1188,48 centred at x640 baseline 234, 26/500 replaces plot, cursor and axis text.
- X=46+209i. Label X,367,170,30 baseline 391 at 20/400. Number and unit X,400,170,48 baseline 438 at 41/700 and 20/500, 7 px gap. Separators X−26,373,1,68 for i>0. Last figure Peak G.

### Timers

- Best value 664,107,300,110 baseline 205, 110/700. Unit 30/500 10 px after digits baseline 204. Best date 964,176,260,36 right 1224 baseline 204 at 22/400.
- History i=0…4. Y=262+42i. Date 664,Y−26,180,34 at 22/400. Result 1124,Y−26,100,34 right 1224 at 24/700. Both baseline Y. Bar 850,Y−14,width,12. Reserve 264 px. Example widths 207,253,230,184,115. Shorter time means longer bar, amber for fastest only.
- Empty timer retains list, -- in selected row. Replace value and history with “Not timed yet” 664,170,560,44 baseline 204 at 30/500.

## C · phone

At width W=390, D=0. For 360–430 use D=(W−390)/2 rounded toward zero. Allow vertical scrolling. These are text and drawing allocations. Expand touch targets into whitespace. Keep all chart readings, time and marker tied to one sample in the implementation.

| Element | Allocation | Paint |
|---|---|---|
| Back, title, summary | x16 width W−32, y22/54/88, heights 28/32/24 | baselines 44/82/106 at 16/500, 26/700, 15/400 |
| Graph row i | B=140+128i, left 16,B−18,150,22 and right W−166,B−18,150,22 | baseline B at 14/400 and right-aligned 16/700 |
| Graph | 16,B+10,W−32,92 radius 8 | trace 20,B+16,W−40,80 at 2.2 px. Speed amber shaded, engine white, estimated power amber, oil blue and coolant white. |
| Shared cursor | X=round(20+u(W−40)), X,B+10,1.5,92 | sample X211. Each marker centre X+0.75,B+96−80v, size 8×8. |
| Acceleration | 30+D,670,112,112 | centre 86+D,726, inner radius 28. Sample dot 97+D,702,14,14. Positive right moves right and accelerating moves up. |
| Magnitude and words | x164+D width W−180−D, y675/705, heights 30/23 | baselines 700/722 at 24/700 and 14/400 |
| Save to phone | 164+D,742,W−180−D,40 | radius 8, centred baseline 768 at 16/700 |
| Clock / fetched | 16,801,76,29 and 92,801,W−108,29 | baseline 822 at 15/700 and right-aligned 14/400 |
| Partial warning | 96,797,3,36 and 108,793,W−124,44 | replace fetched message, baselines 810/829, 14/400 |
| Loading | 16,177,W−32,32 | centre baseline 201 at 17/500 over first empty plot. Hide readings and lower controls. |
| Delete prompt | 24,356,W−48,132 | phone only, 78% black scrim. Red rule 46,385,4,69. Lines x65 width W−104 at y386/424 heights 32/26, baselines 412/443 at 22/700 and 16/400. |

Keep the phone implementation in a single offline HTML file. Draw changing graphs in canvas. SVG ids plot, cursor, reticle and point give reusable geometry. The SVG is a reference with fragment-selected layers, no application logic. Preserve native text for accessibility.

## Reproduction and rights

Original drawings and scripts in this folder are available under GPL-3.0-or-later. No third-party icon pixels, brand logos, vehicle images, font binaries or vendor materials are included. The graphs follow the project's GPL mockup fixtures. Roboto is a local rendering input.

Run from this directory with a C compiler, pkg-config, Cairo with FreeType, Python 3 and a local variable Roboto TTF. Set ROBOTO to its absolute filename.

```sh
rtk proxy sh source/render.sh "$ROBOTO"
rtk proxy sh source/build.sh "$ROBOTO"
rtk proxy python3 source/review.py /tmp/OpenP2000-Classic-Instrument.pdf
```

- source/directions.c and source/render.sh reproduce the original comparison PNGs with Cairo, FreeType and solid or linear fills.
- source/art.c reuses those primitives. gauge paints the panel and shared still. screen composes lists, shaded plots and history. phone draws the four fixtures. style draws the reference. icon, watch, small and brush construct metal forms with layered gradients, hand-drawn shapes, bevels and directional grain. Exported icons include finishing at their target sizes. Use the baked panel icons as delivered.
- source/build.sh invokes the final renderer and source/finish.py. The latter draws the independent SVG with paths and native text, tags sRGB and validates dimensions, counts, alpha types, sizes and identical stills. source/review.py packages the reference PNGs losslessly into the eight-page PDF. The review PDF stays outside the repo.
- source/inventory.py regenerates FILES.tsv. Run it last after any edits.

## Differences, assumptions and open decisions

- Used the Performance panel's row icon rail and offsets, retaining the mockup's words and order. A small split dial identifies the prior best. The ordinary result is a separate example under Result. With no data, placeholders replace all numbers. The fixed unlit bar is part of the still.
- Added “est.” to Peak power per the accuracy rule. The oil and coolant graph shows both available signals to match the paired readout. Day secondary colours and the focus tint were selected for contrast. No new metric or action.
- Sample date, time, graph heights and values are the supplied illustrative fixtures. They are not internally synchronised telemetry. Never infer calibration, range, replay timestamps or the acceleration scale from them. Confirm bar normalisation, time range handling and acceleration scaling with the product owner before implementing. The illustrated hero accommodates up to two integer digits.
- The delete artwork includes only the specified warning. Confirm action labels and placement before implementing deletion. Partial is a wording example, draw only genuinely fetched samples. No control for deletion or invented interaction is implied.
- Phone references use local Roboto. Device system fallback may change text widths. Verify wrapping in the final HTML.

## Acceptance checks

1. Inspected native and scaled panel previews for one-glance time hierarchy. A real 40 cm wide arm's-length test remains open.
2. Compared the Performance and Home screenshots with the final page. Shared 24 px gutter, header, 96/41 numerals, 36 segments, 78 px row rhythm and metal icons. Only page four is highlighted.
3. Inspected reduced greyscale Drives and Timers in both themes and One drive. Edge, tonal fade, bold row and cursor remain distinguishable. Actual 80 cm viewing is untested.
4. Renderer and export checks passed for 12 panel files, 10 car screens, 4 phone PNGs, 14 icons and one sheet. Checked narrow phone text slots at 360, 390 and 430. SVG parsed at 10,182 bytes. All runtime PNGs together including six duplicate stills total 163,585 bytes. Every exported PNG under 100,000 bytes. Panel RGB floor checked in renderer.
5. Offline drawings only. No animation or real-time effects required. Inspected dark gradients and grey labels in previews. Hardware banding, real video compositing, warning overlap in the host, physical viewing distances and runtime performance remain unverified. No connection to the unit.
