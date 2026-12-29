# Atorie icons

| File | Use |
|---|---|
| `icon-black.svg`, `png/icon-black-{32…1024}.png` | White on black. The default. |
| `icon-white.svg`, `png/icon-white-{32…1024}.png` | Black on white. |
| `atorie.ico` | Windows icon, white on black, 16 to 256 px. |

The icon is 手, the character for hand, in a rounded square. All files have transparent corners outside it.

Remake the PNG and ICO files after changing an SVG (from the repository root):

```sh
nix shell nixpkgs#librsvg nixpkgs#imagemagick -c sh docs/brand/export.sh
```
