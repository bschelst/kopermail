# gpui-pre 0.3.8 patches

Upstream: crates.io `gpui-pre 0.3.8`. Wired in via `[patch.crates-io]` in the root `Cargo.toml`. `examples/`, `tests/` and `docs/` are left out; their `[[example]]` and `[[test]]` targets are removed from `Cargo.toml`.

## Changed files

| File | Change | Why |
|---|---|---|
| `src/text_system/font_fallbacks.rs` | `set_font_index_file` and `font_index_file` | Where the text system keeps its list of the system fonts between two starts |
| `src/text_system/line.rs` | `paint_line` and `paint_line_background` place each wrapped line from its leftmost glyph (`segment_left_edges`) instead of its first glyph | Right-to-left runs come back from shaping in visual order over the unwrapped line, so a wrapped Arabic line started off its own right edge and overflowed (GitHub issue 64) |
| `src/elements/div.rs` | `ActiveTooltip`, `set_tooltip_on_window` and `register_tooltip_mouse_handlers` are `pub` instead of `pub(crate)` | The message text elements in `app-ui-kit` show a link's URL in a tooltip on hover, with the same delay and hide rules as `InteractiveText` |
| `src/platform.rs` | `Image::to_image_data` decodes a GIF with `decode_gif`: at most 1000 frames and 256 MiB of decoded frames, the frames so far are kept, a canvas over that size is refused before decoding | Every frame is a full RGBA picture, a small GIF in a mail could fill the memory |
| `src/window/prompts.rs` | The detail text of the fallback prompt has the width of the box | A longer text ran out of the box and was cut, on Linux this prompt is the one of a mail in its own window |
