cosmic-text 0.19.0 from crates.io, with one change in `src/font/system.rs`.

`FontMatchKey::new` opened each font file again to see if the font is variable, for every new
family and weight. The answer is now kept per face (`weight_axes`). Benches, tests, samples and
demo fonts of the crate are left out.
