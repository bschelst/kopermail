# Kopermail themes

A theme changes the colours of Kopermail, and can put a picture behind a part of
the window. It is one JSON file plus, if you want them, a few pictures. A theme
holds no code. Kopermail checks every colour and redraws every picture before it
shows anything.

The themes in this folder are the gallery you see in Settings > Add-ons > From
Kopermail. To try your own theme, use Add theme file… on that page and pick your
`.json` file. Its pictures have to sit in the same folder.

## The file

The file name is the theme id. It can only use `a-z`, `0-9` and `-`, with at most
40 characters (`harbour-night.json`).

```json
{
  "name": "Harbour Night",
  "author": "Kopermail",
  "base": "dark",
  "colors": {
    "background": "#1b2130",
    "surface": "#232a3b",
    "border": "#364057",
    "text": "#e7eaf0",
    "muted": "#a9b1c2",
    "accent": "#e0a458"
  },
  "areas": {
    "folders": {
      "background": "#151a27",
      "selected": "#2c3850",
      "image": "harbour-night-folders.jpg",
      "veil": 0.72
    }
  }
}
```

- `base` is `light` or `dark`. Kopermail starts from that look and puts your
  colours over it.
- Colours are always written as `#rrggbb`, nothing else.
- `on_accent` is optional. It is the colour of the text on accent buttons. If
  you leave it out, Kopermail picks black or white, whichever reads better.
- `areas` is optional. The areas are `top_bar`, `rail`, `ribbon`, `folders`,
  `list` and `reader`. Each one can set `background`, `card`, `text`, `muted`,
  `selected`, `image` and `veil`. Whatever an area leaves out comes from
  `colors`.
- Fields Kopermail does not know make the file fail. A typo does not just get
  skipped without a word.

## Readability rules

A theme that is hard to read is refused, and Settings > Add-ons shows the
reason. These are the minimum contrast ratios (WCAG):

- text on the background, the surface, each area background and its cards: 4.5
- grey (`muted`) text on those same backgrounds: 3.0
- the accent on the background and on the surface: 3.0
- the label text on the accent: 3.0
- text on a selected line: 4.5

## Pictures

- PNG, JPEG or GIF, given as a plain file name (`folders.png`). No folders, no
  `..`, no names that start with a dot, no Windows device names like `con`.
- At most 10 MB and 8000 pixels on a side. Kopermail decodes the picture with
  limits and saves it again as a new PNG of at most 1600 pixels. Only that copy
  is ever shown.
- `veil` is a layer in the area's background colour over the picture, from 0.6
  to 0.95 (0.7 if you leave it out). It keeps the text readable on any picture.

## Adding a theme to the gallery

Put the JSON file and its pictures in this folder, and add an entry to
`index.json` with the SHA-256 of every file:

```json
{
  "id": "harbour-night",
  "name": "Harbour Night",
  "author": "Kopermail",
  "description": "Deep blue with warm harbour lights behind the folders.",
  "files": [
    { "name": "harbour-night.json", "sha256": "…" },
    { "name": "harbour-night-folders.jpg", "sha256": "…" }
  ],
  "preview": { "name": "harbour-night-preview.png", "sha256": "…" }
}
```

`sha256sum harbour-night.json` gives the hash. `preview` is a screenshot for the
card in Settings, at most 2 MB. Kopermail scales it down and checks it like any
other picture. Without one, the card shows the Kopermail logo.

After every change to `index.json`, sign it with `./sign.sh`. That writes
`index.json.sig`. Kopermail 0.4.74 and later only use a list with a good
signature, so a list someone else changed is refused. The signing key is not in
the repository. Only the maintainer can add a theme to the gallery. Anyone else
can still share a theme as a file, through "Add theme file…".

## Photo credits

All photos in the themes below are CC0, so free to use.

- Cyber Grime: [Neon Tokyo](https://stocksnap.io/photo/neon-tokyo-VWWBOFQBGZ), [Street Neon](https://stocksnap.io/photo/street-neon-4AGMHST0M6)
- Pixie Dust: [glitter](https://stocksnap.io/photo/shimmering-red-QM21MDOXMG), [blurred lights](https://stocksnap.io/photo/abstract-background-EUEOURVP4A), [bokeh](https://www.rawpixel.com/image/5959146/free-public-domain-cc0-photo)
- Swan Lake: [White Swan](https://stocksnap.io/photo/white-swan-S7ERPWK1U6), [Swan Beak](https://stocksnap.io/photo/swan-beak-V64KCZPZEF)
- Highland Plaid: [tartan](https://www.rawpixel.com/image/5943421/free-public-domain-cc0-photo), [Highland Cow](https://stocksnap.io/photo/highland-cow-BAXQWUHVKB)
- Royal Berry: [berries](https://www.rawpixel.com/image/432315/free-photo-image-fruit-agriculture-berry), [blueberry close up](https://www.rawpixel.com/image/6040639/photo-image-public-domain-blue-food)
- Happy Tails: [golden retriever](https://www.rawpixel.com/image/5905273/photo-image-public-domain-golden-dog), [dog in the leaves](https://www.rawpixel.com/image/5921251/photo-image-background-public-domain-dog), [autumn path](https://stocksnap.io/photo/autumn-path-SBPB82MIOJ)
