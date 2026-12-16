cosmic-text 0.19.0 from crates.io, changed in `src/font/system.rs` only.

`FontMatchKey::new` opened each font file again to see if the font is variable, for every new
family and weight. The answer is now kept per face (`weight_axes`). `new_with_system_db`, `weight_axes` and
`set_weight_axes` are new: the app keeps the list of the system fonts between two starts. Benches, tests, samples and
demo fonts of the crate are left out.
