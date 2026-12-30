# Autofocus areas by camera brand

Conrod uses the camera's autofocus area to choose the main subject when the
detector misses (`crates/conrod-engine/src/afsubject.rs`). A scan reads the tags
itself, from the header it has open anyway: Canon's in
`crates/conrod-io/src/canon_af.rs`, the others' in
`crates/conrod-io/src/makers.rs`. `crates/conrod-io/src/af.rs` turns them into
fractions of the upright frame. The `focus_points` command does the same for an
album already scanned, and asks `exiftool -n -json -G1` about the frames with
nothing to read natively.

Which file types and cameras were tried is in [raw-support.md](raw-support.md).

Tag names and units were checked against the ExifTool 13.58 tag database
(`exiftool -listx` and the `Image::ExifTool` Perl tables).

| Brand | Files | Tags read | Supported |
|---|---|---|---|
| Canon | CR3, CR2 | `AFPointsInFocus` bitmap, `AFAreaXPositions`/`AFAreaYPositions`/`AFAreaWidths`/`AFAreaHeights`, `AFImageWidth`/`AFImageHeight`, `AFAreaMode`, `ValidAFPoints` | Yes. Read today in the app, one point or the union of an in-focus grid |
| Sony | ARW | `FocusLocation` (`w h x y`, image pixels), `FocusFrameSize` (`w h flag`), `FocusMode` | Yes, one point. Bodies before about 2016 write none |
| Fujifilm | RAF | `FocusPixel` (`x y`, image pixels), `FocusMode` | Yes, one point |
| Panasonic, Leica RWL | RW2, RWL | `AFPointPosition` (x y as 0..1 of the image), `AFAreaMode`, `FocusMode` | Yes, one point, when the photographer chose one area |
| Olympus / OM System | ORF | `AFPointSelected` (four 0..1 fractions of the image: the target's corners), `FocusMode` | Yes, one point or a target box |
| Nikon | NEF | `AFAreaXPosition`/`AFAreaYPosition`/`AFAreaWidth`/`AFAreaHeight` (Nikon AFInfo2, Z-series and contrast-detect bodies), `AFImageWidth`/`AFImageHeight`; older Canon-style `AFAreaXPositions`/`AFAreaYPositions` arrays as a fallback | Not in a scan. The parser is written and unit tested, but only the `focus_points` command reaches it, through ExifTool. None of the nine DSLRs tried writes a position, only the number of a focus point |
| Pentax, Samsung | PEF, SRW | none | No |

## Geometry, per maker

- Canon: offset from the centre of the AF image, y upwards. Verified on an EOS
  R7; the bitmap is also read natively from the MakerNote
  (`crates/conrod-io/src/canon_af.rs`).
- Nikon: `AFAreaXPosition`/`AFAreaYPosition` are documented by ExifTool as
  "center of AF area in AFImage coordinates" (`Nikon.pm`, tag 0x14/0x16 and
  0x4a/0x4c for AFInfo2, 0x2e/0x30 for the Z-series). The fields are unsigned,
  so they are image pixels with a top-left origin, not a signed centre offset.
- Sony: `FocusLocation` is four `int16u` (`Sony.pm` 0x2027) whose first two are
  the image size, and those are the canvas: the file's `ImageWidth` is the
  sensor's with its borders (7168 by 5120 on an A7 IV whose picture is 7008 by
  4672), which is not even the picture's shape. If no focus location could be stored the body writes the
  centre. `FocusFrameSize` 0x2037 is `width height flag`, flag zero meaning the
  size is unknown.
- Fujifilm: `FocusPixel` is `int16u[2]` in image pixels (`FujiFilm.pm` 0x1023).
- Panasonic: `AFPointPosition` is `rational64u[2]`, "X Y coordinates of primary
  AF area center, in the range 0.0 to 1.0" (`Panasonic.pm` 0x4d).
- Olympus / OM System: `AFPointSelected` is `rational64s[5]`; ExifTool drops a
  leading undefined value and prints `(x1%,y1%) (x2%,y2%)`, so `-n` gives four
  0..1 fractions of the image, top-left origin (`Olympus.pm` 0x0305). A single
  target is written as a degenerate box (all four values equal); Conrod then
  centres its default small square on that point. The packed `AFAreas` boxes are
  not read.

## When a point is not believed

A body that did not autofocus often still writes a point, the middle of the
frame or the last one used. Taken as the subject, it would park the real car as
background, so these name no area:

- Focused by hand: `FocusMode` 0 on Sony, 1 on Fujifilm (an X100V writes the
  middle), 2 on Panasonic, 10 on Olympus (an E-PM1 writes the middle).
- Panasonic's multi-area modes, where the second number of `AFAreaMode` is not
  zero (`0 49` is 49-area): the one file seen, a Leica V-LUX (Typ 114), writes
  the middle of the frame.

## Notable exclusions

- Sony `FocalPlaneAFPointLocation1`..`15` / `FocalPlaneAFPointArea` (old DSLRs):
  the coordinate units are undocumented, so they are not used.
- Olympus `AFTargetInfo` / `FocusInfo:AFPointDetails`: undocumented encodings,
  not used; `AFAreas` (packed 0..255 boxes) is not needed while
  `AFPointSelected` gives the target directly.
- Panasonic `AFAreaSize`: ExifTool describes it only as "relative to size of
  image" without saying whether that is a full or half extent, so the area is
  the point with a default size.
- Nikon `AFPointSelected` (menu/custom setting) and `AFPointsSelected` (a bit
  mask of sensor indices) carry no coordinates; the geometry is the AFInfo2
  fields above.

## Verification status

Conrod's own reading of each file was held against ExifTool 12.76's of the same
file, and the box was looked at on the picture
(`crates/conrod-io/examples/raw_check.rs`).

- Sony, 3 cameras (A7 III upright, A7 IV, A6300): off-centre points, each on
  something with detail to focus on.
- Olympus and OM System, 8 cameras: three write an off-centre point (OM-1, E-600,
  E-PL1), on or at the edge of the subject. The others write the middle.
- Fujifilm (4 cameras) and Panasonic or Leica RWL (5 cameras): every file has its
  point in the middle of the frame, so an off-centre one is still unproven.
- Nikon: nine DSLRs, none with a position. No Z-series file was at hand, so its
  parser is verified by unit tests only.
- Unit tests per brand live in `crates/conrod-io/src/af.rs`; each passes a
  synthetic `-n -json -G1` record and checks the resulting fractions.

## When there is no area

A frame with no AF tags, an unknown body, a mirrored orientation, or a canvas
whose aspect no longer matches the frame (cropped after capture) has no area.
`af::read` answers `None` and the cull keeps the existing sharpest-car
behaviour; the camera's word is evidence, never a veto.
