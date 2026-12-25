# Vendored crates

`i-slint-renderer-femtovg/` is Slint's femtovg renderer, version 1.19.0 from
crates.io, patched in through `[patch.crates-io]` in the root `Cargo.toml`.
It is byte-identical to that release except for the changes named here, each
named in the header of every file it touches.

`draw_glyph_run` in `itemrenderer.rs`: since Slint 1.19 a centered label in a
box of odd physical size is drawn from a half-pixel origin, and femtovg's
nearest-sampled glyph atlas then drops or doubles rows of each glyph (issue
271). We draw each glyph run from a whole-pixel origin instead.
`crates/greycard-ui/tests/text_pixel_grid.rs` tests it.

`interface_colors.rs`, and its calls in `itemrenderer.rs`, `images.rs`, and
`lib.rs`: a re-encoding of every color and pixel buffer the renderer draws,
native textures aside. A Mac's window tagged with the monitor's color space
shows the picture as it is, encoded for that monitor; the interface, drawn
as sRGB values, is re-encoded for the same space so it looks as it does in
an sRGB window (`crates/greycard-ui/src/layer_space.rs`). Nothing sets one
off a Mac, and with none set nothing changes.
`crates/greycard-ui/tests/interface_colors.rs` tests it.

The copy goes when Slint fixes the first upstream and offers a way to the
second, a color-managed surface.

Added by Conrod's L02: the switch is also read as `CONROD_TEXT_SNAP` (checked first),
so the port can turn the whole-pixel origins off with its own prefix. Defaults are
unchanged: on unless one of the two is `0`.
