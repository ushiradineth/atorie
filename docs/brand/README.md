# Atorie icons

| File | Use |
|---|---|
| `icon-black.svg`, `png/icon-black-{96…1024}.png` | White on black, with ring and cat ears. The default, from 96 px up. |
| `icon-white.svg`, `png/icon-white-{96…1024}.png` | The same, black on white. |
| `icon-small-black.svg`, `png/icon-small-black-{32,64}.png` | White on black, 手 alone. Use at 64 px and below. |
| `icon-small-white.svg`, `png/icon-small-white-{32,64}.png` | The same, black on white. |
| `atorie.ico` | Windows icon, white on black: 16 to 64 px plain, 128 and 256 px with ears. |

All have transparent corners outside the rounded square.

Remake the PNG and ICO files after changing an SVG (from the repository root):

```sh
nix shell nixpkgs#librsvg nixpkgs#imagemagick -c sh docs/brand/export.sh
```

`source/icons-sheet.png` is the owner's preview sheet that the shapes were traced from.
`compare.png` shows the sheet beside these files, with differing pixels of the largest icon in red.
