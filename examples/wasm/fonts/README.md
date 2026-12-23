# Xila web typography

Deployment copies from `xila-project/brand`, commit `a7f0b4441c2328935d92970a585cdfe999f0537e`, identity version `1.1.0`.

The favicon `images/favicon.svg` is `assets/favicon/favicon.svg` from `xila-project/brand`, commit `a9e95e72a1eca6d9b2d0f577095f4aebba721f14`, identity version `2.0.0`.

Montserrat 9.000 is the shared proportional family: Regular 400 for text, SemiBold 600 for headings, and Bold 700 for emphasis. The normal and italic variable WOFF2 files retain the upstream SIL Open Font License in `OFL.txt`. `montserrat.css` references only local font files.

The italic file is the brand export. The page has no italic text, so a browser does not download it.

`Montserrat-normal.woff2` is a subset of `fonts/Montserrat-Variable.ttf` from the same brand commit. It has the weights 400 to 700 and the Latin characters with their extensions for the languages of the demonstration, Polish included. It is 36,680 bytes. The brand export is 215,968 bytes. A browser uses a system font for other characters, for example in a file name or in a Japanese or Chinese message. Generate the file with `fontTools` 4.60.1 from a checkout of the brand repository:

```sh
fonttools varLib.instancer brand/fonts/Montserrat-Variable.ttf wght=400:700 -o scratch.ttf
pyftsubset scratch.ttf --no-hinting --desubroutinize --flavor=woff2 \
  --unicodes="U+0000-017F,U+0218-021B,U+02BB-02BC,U+02C6,U+02DA,U+02DC,U+0304,U+0308,U+0329,U+1E9E,U+2000-206F,U+20AC,U+2122,U+2190-2193,U+2212,U+2215,U+2248,U+2264-2265,U+FEFF,U+FFFD" \
  --output-file=examples/wasm/fonts/Montserrat-normal.woff2
```

Update these files from the reviewed brand repository and record the exact imported commit. Do not edit the font binaries in another way or fetch private repository assets during a consumer build. Monospace code and terminal fonts keep their existing independent role.
