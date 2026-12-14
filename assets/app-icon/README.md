# FilmCraft app icon

**Logo:** a white **F**, with the film frame's top bar slanted, and an orange play triangle inside
it, on a black rounded tile. The play triangle is the editing mark; the F stands for FilmCraft.

![the logo](../../assets/app-icon/filmcraft-logo-1024.png)

## Palette

| Colour | Hex | Used for |
|---|---|---|
| Tile | `#000000` | the field behind the letter |
| Letter | `#f2f1ee` | the F |
| Play (accent) | `#f97316` | the play triangle |

## Geometry and style

- A rounded square tile, corner radius 112 of 512 (224 of 1024), full bleed on Windows, Linux and the
  web.
- One thick stroked F, drawn with rounded ends, and a solid play triangle, both centred.
- macOS renders (`filmcraft.icns`, `filmcraft-macos-512.png`) put the tile in Apple's grid (824 of
  1024 px, transparent margin).

## Provenance

The owner supplied the artwork as a 1254 px image. It is kept as
[`filmcraft-logo-1024.png`](filmcraft-logo-1024.png), the master every other icon comes from.
Licence: [LICENSE.txt](LICENSE.txt) (MIT OR Apache-2.0).

## Files

| File | What |
|---|---|
| `filmcraft-logo-1024.png` | master artwork: 1024 px render of the logo, the source of every icon below |
| `filmcraft-1024.png` | the same 1024 px tile, under the name the packages expect |
| `filmcraft-macos-1024.png` | runtime Dock and window icon on macOS at Retina size (embedded by `apps/filmcraft/src/main.rs`) |
| `filmcraft-macos-512.png` | the same tile at 512, for tools that ask for that size |
| `filmcraft.icns` | macOS bundle icon (`CFBundleIconFile`) |
| `filmcraft.ico` | Windows icon, 16–256 px (embedded in `filmcraft.exe` by `apps/filmcraft/build.rs`) |
| `hicolor/<size>/apps/ai.storyteller.filmcraft.png` | Linux icon theme, used by `packaging/linux/ai.storyteller.filmcraft.desktop` |
| `filmcraft.svg`, `filmcraft-small.svg` | the earlier owl artwork, kept for the Nightly channel |

The web app's `apps/filmcraft-web/web/favicon.png` (128 px) comes from the same artwork.

## How the icon reaches each OS

- **macOS:** the window icon set at startup (`ViewportBuilder::with_icon`) is the Dock and app-switcher
  icon when the app runs unbundled. The `.app` bundle points `CFBundleIconFile` at `filmcraft.icns`.
- **Windows:** `build.rs` embeds `filmcraft.ico` as the exe's resource icon (Explorer, Start menu,
  pinned taskbar), and the runtime icon covers the window, taskbar and Alt-Tab.
- **Linux:** the runtime icon plus `with_app_id("ai.storyteller.filmcraft")`, which Wayland matches to
  the `.desktop` file. Install the `hicolor/` tree under `/usr/share/icons/hicolor/` and the desktop
  file under `/usr/share/applications/`.

## Regenerate

`packaging/icons.sh` rebuilds every file above from `filmcraft-logo-1024.png` (needs ImageMagick 7;
`cargo xtask ico` packs the `.ico`, `packaging/icns.py` packs the `.icns`). To change the artwork,
replace `filmcraft-logo-1024.png` and run the script. Every file needs its `.attribution` sidecar and
a row in `ATTRIBUTION.md`.

## Nightly channel

The nightly derivatives are the earlier owl artwork with only the background contribution recoloured,
from the FilmCraft violet (`#8b5cf6`) to the deeper Nightly field (`#3c2a63`). There is no letter
badge or crescent; the app and the Launcher also say the channel in text.

| File | What |
|---|---|
| `filmcraft-nightly.png` | 256 px native icon: the Linux tar member and the runtime icon on Windows/Linux |
| `filmcraft-nightly.ico` | Windows icon, 16–256 px, embedded in `filmcraft.exe` by `build.rs` for the nightly channel only |
| `filmcraft-nightly-1024.png` | 1024 px master for the `.icns` slots |
| `filmcraft-nightly.icns` | macOS bundle icon (`CFBundleIconFile`) of `FilmCraft Nightly.app` |
| `filmcraft-nightly-macos-512.png` | Runtime Dock icon on macOS |

Input/output hashes and the palette recipe are recorded in
[`nightly-provenance.json`](nightly-provenance.json). Stable source files are not recoloured:
`packaging/macos/nightly.sh`, `packaging/linux/nightly.sh` and `packaging/windows/nightly.ps1`
select these files, and nothing in the stable package does.
