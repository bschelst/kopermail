# gpui-pre-wgpu 0.3.8 patches

Upstream: crates.io `gpui-pre-wgpu 0.3.8`. Wired in via `[patch.crates-io]` in the root `Cargo.toml`.

## Changed files

| File | Change | Why |
|---|---|---|
| `src/cosmic_text_system.rs` | `add_fonts` removes installed faces whose family a bundled face also has | Fedora ships Noto Color Emoji as COLRv1 only, which swash cannot draw; the bundled CBDT face of the same family must win the fallback (GitHub issue 8) |
| `src/cosmic_text_system.rs` | `new` scans the system fonts (and runs `fc-match`) on a own thread, the first text use takes it in; `add_fonts` before that waits in a queue | The scan of 2000+ fonts held the main thread 100 ms or more before the window opened |
| `src/cosmic_text_system.rs` | the scan thread also looks up the fonts of the first screen (`warm_matches`) | That comparing of all faces held the first frame some 200 ms |
| `src/font_index.rs`, `src/cosmic_text_system.rs` | the list of the system fonts is kept in a file (`gpui::set_font_index_file`) and used again while the font folders did not change | With the font files not in memory the scan took a second, and the first text waits for it |
| `src/wgpu_context.rs`, `src/wgpu_renderer.rs` | `WgpuContext::warm_up` loads the vulkan drivers on a own thread at the start, the first renderer takes that instance; its surfaces bring the display of the window | Loading the drivers and EGL held the window some 100 ms |
