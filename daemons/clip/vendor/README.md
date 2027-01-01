# Nothing is vendored here any more

Two patched crates were in this folder, `tantivy-sstable` 0.7.0 and `turso_core` 0.8.4. Both
were needed only by the feature `fts` of Turso, and only the clipboard's full-text index
used that. The index is gone, so every package builds with `turso` 0.8.4 as it is
published, without that feature and without a `[patch.crates-io]`.

The folder itself is still named in `framework/nix/workspace-source.nix` and in
`lenses/tv/toolchain/nix/tv.nix`, which copy it into their sources. Remove it together with
those lines.
