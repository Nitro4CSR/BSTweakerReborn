# bst-gui built-in assets

| File | Source | Licence |
|---|---|---|
| `link_connected.png` | rendered from the "link" icon of [Font Awesome Free 5.15.4](https://fontawesome.com) (solid) | [CC BY 4.0](https://fontawesome.com/license/free) — © Fonticons, Inc. |
| `link_disconnected.png` | drawn for BSTweaker Reborn (procedural, PIL) | GPL-3.0-or-later (project licence) |
| `column.png` | drawn for BSTweaker Reborn (list/details glyph, PIL) | GPL-3.0-or-later (project licence) |
| `app-icon.svg` | BSTweaker Reborn phoenix app icon — project artwork (Nitro4CSR); mirror-symmetric wings, turned head drawn once | GPL-3.0-or-later (project licence) |
| `app-icon-notail.svg` | Same phoenix without the tail | GPL-3.0-or-later (project licence) |
| `app-icon.ico`, `app-icon-256.png` | Rendered from `app-icon.svg`: exe icon (16–256 px, embedded by `build.rs`) and window icon | GPL-3.0-or-later (project licence) |

White 64×64 alpha masters; the UI tints them (green/red like 6.9.2's `ChangeColor`).

Users who own BSTweaker 6.9.2 can bake its original icons in instead: drop the extracted PNGs into
`crates/bst-gui/icons/` and rebuild — `build.rs` picks up any PNGs it finds there (see `build.rs`).
The rest of the icons (start, stop, trash, restart, star, column) are drawn as vector shapes at runtime, so the GUI
is complete without any PNGs. Files found in an `icons\` folder next to the exe (e.g. 6.9.2's extracted
`start.png`, `stop.png`, `trash.png`, `restart.png`, `column.png`, …) override the built-ins. 6.9.2's icons are not part of this project and must not be committed.
