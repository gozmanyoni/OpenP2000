# Telemetry panel: approved artwork

`instruments/metal/` has the metal icons the owner approved on 2026-12-28 (transparent, 360 x 360)
and two sheets that show where they go: `pages.png` (Engine, Performance, Trip) and
`profiles.png` (Performance with even boost, with rising boost, without an estimate).

They are sources. The unit never gets them: `openp2000-ui/art/telemetry.py` in the UI fork (patch 0553)
puts them into the page pictures at the size they have on the screen:

    telemetry.py <this repository>/design/telemetry/instruments/metal

The full-screen previews, the vector drafts and the PDF are on the design branch
`feature/telemetry-redesign` (commit `8b530427`), which is not in this repository's history.
What was built from them: [the note](../../kernel-boot/k612/research/telemetry-pages-20261228.md).
