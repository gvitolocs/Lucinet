# App icon sources

The three SVGs are the approved mark (`assets/logo/lucinanet.svg`: the same bent ray, ghost beam and point of light, at
the same coordinates) on a full-bleed square, because iOS rounds the corners itself: `icon.svg` in the mark's own
colours, `dark.svg` on the dark ground with the accent for the ink, `tinted.svg` white on black for the system's tint.
The PNGs in `Sources/Assets.xcassets/AppIcon.appiconset` are 1024 px renders with no alpha channel:

    rsvg-convert -w 1024 -h 1024 icon.svg -o a.png && sips -s format bmp a.png --out a.bmp && sips -s format png a.bmp --out icon.png
