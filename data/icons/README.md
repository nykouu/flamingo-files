# Bundled icons

- `tabler/`: [Tabler Icons](https://github.com/tabler/tabler-icons) outline set, MIT
  (`LICENSES/tabler-icons-MIT.txt`). Unmodified.
- `tabler-symbolic/`: the same icons with strokes converted to filled outlines
  so GTK can recolour them (`cargo run -p tuck-core --example convert_icons`).
- `tabler-all.zst`: Tabler Icons' whole outline set (3.58.0, 5,579 icons), converted like
  `tabler-symbolic/` and packed with their names, categories and tags
  (`dev/pack-tabler.py`), MIT. The symbols a folder can carry (Properties ›
  Customization); written out once into the cache as an icon theme folder.
- `material/`: [Material Symbols](https://github.com/google/material-design-icons)
  Rounded, Apache-2.0 (`LICENSES/material-symbols-Apache-2.0.txt`). Unmodified.

Added since: Tabler `sparkles`, `columns-3`, `settings` and `puzzle`; Material `cleaning_services`, `view_column`, `settings`, `mop` and `extension`. The Cleaner uses Material's `mop` (a broom) in both styles, since Tabler has no broom; it is copied into `tabler-symbolic/` for that.

`flamingo/view-columns-symbolic.svg`: Column View's icon in the System icon style when the icon theme has none (Adwaita has none), original artwork in the weights of Adwaita's `view-dual-symbolic`, GPL-3.0-or-later like Flamingo Files.

Flamingo Files’ folder and document icons are original artwork generated in code
(`crates/tuck-core/src/icons.rs`); emblems reuse the Tabler glyphs above.

## App icon

`app/io.github.nykouu.FlamingoFiles.svg` is Tuck's logo (kept by Flamingo Files for now), original artwork supplied by Tuck's author, centred on a square canvas. The PNG sizes in `app/hicolor/` are rendered from it with `cargo run -p tuck-core --example render_icon -- data/icons/app`.
