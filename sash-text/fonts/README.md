<!-- SPDX-License-Identifier: Apache-2.0 -->

# Bundled fonts

`Manrope[wght].ttf`: Manrope, a variable font (weight axis 200 to 800), by Mikhail
Sharanda and The Manrope Project Authors, under the SIL Open Font License 1.1
(`OFL.txt`, kept next to the font). No Reserved Font Name is declared. It is embedded
into sash-text with `include_bytes!` and is never sold on its own.

Source: github.com/google/fonts, `ofl/manrope` at commit
b31870aff700ab7a1d74fa0c6887d95beb9e0037.

| File | sha256 |
|---|---|
| Manrope[wght].ttf | 3ae11c49db0455a3cc33e37d380f20fdb8c7f8b41dc07625c177e3d87a9d6ae6 |
| OFL.txt | 58172e0c0fac2cda8a37b348164bb55e44b0e69051e557e92b1d3f6910141f7b |

`DMSans[opsz,wght].ttf`: DM Sans, a variable font (optical size axis 9 to 40, weight
axis 100 to 1000), by Colophon Foundry and The DM Sans Project Authors, under the SIL
Open Font License 1.1 (`OFL-DMSans.txt`, kept next to the font). No Reserved Font Name
is declared. The lock screen's typeface (owner, 2026-12-14); embedded with
`include_bytes!`, never sold on its own. sash-text sets its optical size to the text
size, as browsers do.

Source: github.com/google/fonts, `ofl/dmsans` on `main`, whose head was
97b86ff6f36da243cc5de16185f9e82eebec2970 when it was downloaded (2026-12-14).

| File | sha256 |
|---|---|
| DMSans[opsz,wght].ttf | 8cd08d97e89c24d0aa92edd2f0f4c8ee6195eee9b7c9f154865a58b02f0c1c0d |
| OFL-DMSans.txt | 9af36190332437f5ecd09974de43c1f7c77a310a996cdd8ceb25628b458840e1 |

`JetBrainsMono[wght].ttf`: JetBrains Mono, a variable monospaced font (weight axis 100
to 800), by The JetBrains Mono Project Authors, under the SIL Open Font License 1.1
(`OFL-JetBrainsMono.txt`, kept next to the font). No Reserved Font Name is declared.
The Text Editor's text (owner, 2026-12-14); embedded with `include_bytes!`, never sold
on its own.

Source: the release v2.304 at github.com/JetBrains/JetBrainsMono
(`JetBrainsMono-2.304.zip`, `fonts/variable/JetBrainsMono[wght].ttf` and `OFL.txt`).
The release publishes no checksum; the zip's BLAKE2b matched Arch Linux's
ttf-jetbrains-mono 2.304 package (c54913d1…cb1e9909), downloaded 2026-12-14.

| File | sha256 |
|---|---|
| JetBrainsMono[wght].ttf | 662a196d58f1183bf2d77428b6d5283fe3f45161ab021bea4036bc98e5cac016 |
| OFL-JetBrainsMono.txt | 30f0c136e3c88e422d0791acd97238870f9054a9729bc34cf2ff0d4ed8cac4ad |

The fallback fonts (Noto, DejaVu) are never bundled: they are read from
/usr/share/fonts when installed (see `src/fonts.rs`).
