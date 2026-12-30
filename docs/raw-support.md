# RAW files Conrod reads

Conrod does not develop RAW files. It judges the JPEG the camera puts inside each
one, and reads the time, settings and focus point from the header. So a file type
is supported when that JPEG is there and large enough, and every camera decides
that for itself.

A type is on this list only when real files of it read correctly: the picture
upright, and the camera, time, shutter and aperture the same as ExifTool's.

| Maker | Files | Picture inside | Cameras tried |
|---|---|---|---|
| Canon | CR3, CR2 | Full size; 1500 to 1700 pixels wide in the oldest CR2 | Tested the most, on whole shoots |
| Nikon | NEF | Full size | 9: D70, D80, D90, D200, D300, D700, D800E, D810, D5100 |
| Sony | ARW | 1616 pixels; full size on the A7 IV | 8: A500, A5000, A6300, A7 II, A7 III, A7 IV, NEX-5N, NEX-7 |
| Olympus, OM System | ORF | 3200 pixels; 1600 on the E-410 | 14: E-30, E-410, E-600, E-M5, E-M10, E-P3, E-PL1, E-PL7, E-PM1, OM-1, TG-4, TG-6, TG-7, XZ-1 |
| Panasonic | RW2 | 1920 pixels | 6: GF1, GF3, GF7, GH4, LX3, LX7 |
| Fujifilm | RAF | 1280 to 1920 pixels; 4416 on the X100V | 5: S5000, S5500, X-E1, X-E2, X100V |
| Samsung | SRW | Full size | 5: Galaxy NX, NX1, NX20, NX500, NX3000 |
| Pentax | PEF | Full size | 2: K-1 Mark II, K-x |
| Leica (made with Panasonic) | RWL | 1920 pixels | 2: D-LUX (Typ 109), V-LUX (Typ 114) |

A newer camera of these makers will probably read, as the layouts have barely
changed. No Nikon Z, and nothing newer than the OM-1, A7 IV and TG-7, was at hand.

## What to expect

- **Fewer stars on a small picture.** Fine detail is gone from a picture 1616 to
  1920 pixels wide, so a sharp subject cannot score as it would at full size.
  Fourteen full-size photos were shrunk and scored again at the motorsport
  strictness (`critical`): at 1616 pixels they lost 1.4 stars on average and none
  got more than three, at 1920 pixels they lost 0.9, and at 3200 pixels they lost
  nothing. The order within one camera's shoot mostly holds. An album that mixes
  such a camera with a full-size one favours the full-size one. The oldest Canon
  CR2 files have always had this.
- **Writing.** Stars, labels and keywords go into an `.xmp` beside the file. With
  **Write sidecars next to RAW files** off, only Canon files are written into.
  ExifTool can write into most of the others and refuses some (a Galaxy NX's), and
  Conrod does not try.
- **Stars from the camera** are read when they are in the file's EXIF or XMP.
- **Focus points**: see [af-support.md](af-support.md).
- **Two identical cameras** are told apart by their serial number, which Conrod
  finds for Nikon, Olympus, OM System, Panasonic, Fujifilm from the X series on,
  and recent Sony. For the others the lens has to differ, or their bursts mix.

## Refused, with the reason on the photo

Cameras whose files hold only a thumbnail: the Sony A100 (640 pixels) and the
Olympus C-5050 Zoom, C-8080, SP-350 and SP-500 UZ. The limit is 1000 pixels on
the long edge.

## Not read

- **DNG**: of nine cameras' files, five hold nothing larger than 960 pixels (DJI,
  Leica and an older Ricoh among them) and would need developing. Lightroom also
  ignores an `.xmp` beside a DNG, so the stars would not arrive there.
- **NRW** (Nikon Coolpix): no sample file was at hand.
- **CRW, X3F, DCR, KDC, 3FR, IIQ** and other rare types.

## The sample files

Ninety-two files, none of them in this repository:

- [drewnoakes/metadata-extractor-images](https://github.com/drewnoakes/metadata-extractor-images),
  "free to use these media files however you wish".
- [immich-app/test-assets](https://github.com/immich-app/test-assets), under
  `formats/raw`, public domain.

To run the same checks on other files, with ExifTool on the PATH:

```
CONROD_RAW_SAMPLES=folder cargo test -p conrod-io --test raw_samples -- --nocapture
cargo run --release -p conrod-io --example raw_check -- folder pictures
```
