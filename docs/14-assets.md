# Third-party / local assets (not committed)

Never committed (see `.gitignore`). Icons are baked into the exe at build time from `crates/bst-gui/icons/`;
`Utils\` is loaded at runtime from next to the exe and `build.bat` copies it into `dist\`.

## crates/bst-gui/icons/  (optional compile-time icon override)
BSTweaker 6.9.2's icons are **DevExpress** commercial assets (the app is built on DevExpress XtraEditors/XtraBars/
XtraGrid). They are not ours to redistribute. The GUI ships its own icons; to bake 6.9.2's in instead, extract
them into this folder and rebuild: `re/tools/extract_692_icons.py <BSTweaker6 dir> crates/bst-gui/icons`.
`build.rs` embeds any of `link_connected|link_disconnected|start|stop|trash|restart|star_empty|star_filled|column`
`.png` found there. Nothing is loaded from disk at runtime. git-ignored.

## Utils\  (Xposed, Root tab)
rovo89's Xposed (GPL-3.0) + Chainfire's SuperSU. Supplied locally; the installer apk can also be fetched with
`bst-cli fetch-assets`. SHA-256 of the BSTweaker 6 reference copies (verify downloads/supplied files against
these):

```
XposedInstaller_3.1.5.apk      77c99878691657a6ddc8a98b4dd3487da54c1cf421cbc880e4e32fc50e14fd32
xposed-v89-sdk25-x86.zip       e65e29c517cf86851ad4b25e0f65a4cfdcd8b5c4fd62d55c69e73a9391c2b163
xposed-v89-sdk25-x86_64.zip    16f01ab09560ac6a219307a3ae7568cdfdd7498d41fd6a20b9ea161677867f84
SuperSU_v2.79.apk              c2c48c9d29487af6040781203bbeee3c59cec7bc0fae5e4d15223fca86bcead7
```

A mirror's build of the installer apk may differ from this reference and still be valid; `fetch-assets` accepts
any structurally valid APK and reports whether the SHA-256 matches. The framework zips have no stable download
and do not work on BlueStacks 5.22 (read-only `/system`); they are only useful on older builds.
