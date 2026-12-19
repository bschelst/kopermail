# Kopermail themes

A theme changes the colours of Kopermail, and can put a picture behind a part of
the window. It is one JSON file plus, if you want them, a few pictures. A theme
holds no code. Kopermail checks every colour and redraws every picture before it
shows anything.

The themes in this folder, each in its own folder named after the theme id, are the gallery you see in Settings > Add-ons > From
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

Put the JSON file and its pictures in a folder with the theme id as its name
(`harbour-night/harbour-night.json`), and add an entry to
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

`sha256sum harbour-night/harbour-night.json` gives the hash. The names in the
entry are the plain file names, without the folder. `preview` is a screenshot for the
card in Settings, at most 2 MB. Kopermail scales it down and checks it like any
other picture. Without one, the card shows the Kopermail logo.

After every change to `index.json`, sign it with `./sign.sh`. That writes
`index.json.sig`. Kopermail 0.4.74 and later only use a list with a good
signature, so a list someone else changed is refused. The signing key is not in
the repository. Only the maintainer can add a theme to the gallery. Anyone else
can still share a theme as a file, through "Add theme file…".

## Photo credits

The photos in the themes below are CC0 or public domain, so free to use. Ginger Garden is the exception: those are own photos of the cat of the author.

- Cyber Grime: [Neon Tokyo](https://stocksnap.io/photo/neon-tokyo-VWWBOFQBGZ), [Street Neon](https://stocksnap.io/photo/street-neon-4AGMHST0M6)
- Pixie Dust: [glitter](https://stocksnap.io/photo/shimmering-red-QM21MDOXMG), [blurred lights](https://stocksnap.io/photo/abstract-background-EUEOURVP4A), [bokeh](https://www.rawpixel.com/image/5959146/free-public-domain-cc0-photo)
- Swan Lake: [White Swan](https://stocksnap.io/photo/white-swan-S7ERPWK1U6), [Swan Beak](https://stocksnap.io/photo/swan-beak-V64KCZPZEF)
- Highland Plaid: [tartan](https://www.rawpixel.com/image/5943421/free-public-domain-cc0-photo), [Highland Cow](https://stocksnap.io/photo/highland-cow-BAXQWUHVKB)
- Royal Berry: [berries](https://www.rawpixel.com/image/432315/free-photo-image-fruit-agriculture-berry), [blueberry close up](https://www.rawpixel.com/image/6040639/photo-image-public-domain-blue-food)
- Happy Tails: [golden retriever](https://www.rawpixel.com/image/5905273/photo-image-public-domain-golden-dog), [dog in the leaves](https://www.rawpixel.com/image/5921251/photo-image-background-public-domain-dog), [autumn path](https://stocksnap.io/photo/autumn-path-SBPB82MIOJ)
- Unicorn Dream: [Crescent moon pastel sky](https://www.rawpixel.com/image/3298804/free-photo-image-universe-sky-coast)
- Cotton Candy: [Homeward bound. Pink clouds way](https://www.rawpixel.com/image/5975830/photo-image-cloud-public-domain-nature)
- Butterfly Garden: [Butterfly Flower](https://stocksnap.io/photo/butterfly-flower-D8MNA9WM5N), [Butterfly Flower](https://stocksnap.io/photo/butterfly-flower-GTIZFZN5KS)
- Ballet Rose: [Free pink rose petals image](https://www.rawpixel.com/image/5915390/image-background-flower-public-domain)
- Mermaid Lagoon: [Underwater Ocean](https://stocksnap.io/photo/underwater-ocean-TJA9LBH4WS)
- Dino Park: [Jungle Trail](https://stocksnap.io/photo/jungle-trail-YIEPQCSO8P), [Dinosaur skeleton](https://www.rawpixel.com/image/6039042/dinosaur-skeleton-free-public-domain-cc0-image)
- Rocket Launch: [Colorful photo galaxy stars night](https://www.rawpixel.com/image/3284284/free-photo-image-space-sky-starry)
- Race Day: [Free race car flag](https://www.rawpixel.com/image/5922587/free-race-car-flag-public-domain-cc0-photo), [Colorful vintage racing car](https://www.rawpixel.com/image/564010/red-race-car)
- Football Pitch: [Soccer Ball](https://stocksnap.io/photo/soccer-ball-1Q2U0J72YG), [Soccer Ball](https://stocksnap.io/photo/soccer-ball-FN9W4V6TK5)
- Pirate Cove: [Hakone Pirate Ship](https://commons.wikimedia.org/w/index.php?curid=51099128)
- Kitten Cuddles: [furry kitten](https://www.rawpixel.com/image/3300674/free-photo-image-kitten-cat-animal), [cat face](https://www.rawpixel.com/image/5913327/image-background-face-public-domain), [shorthair kittens](https://www.rawpixel.com/image/5925566/photo-image-public-domain-black-cat), [cat lying down](https://www.rawpixel.com/image/5904107/photo-image-background-public-domain-cat)
- Kitten Night: [A focused kitten](https://commons.wikimedia.org/wiki/File:A_focused_kitten_(Pixabay).jpg), [A seemingly innocent kitten](https://commons.wikimedia.org/wiki/File:A_seemingly_innocent_kitten_(Pixabay).jpg), [A kitten in the hand](https://commons.wikimedia.org/wiki/File:A_kitten_in_the_hand_(Flickr).jpg), [Kitten stare](https://commons.wikimedia.org/wiki/File:Kitten-stare.jpg) (public domain)
- Ginger Garden: own photos
- Pink Parade: [pink flowers](https://www.rawpixel.com/image/3284559/free-photo-image-pink-flowers-botanical), [peonies](https://www.rawpixel.com/image/6037470/peony-background-free-public-domain-cc0-image), [Flowers Nature](https://stocksnap.io/photo/flowers-nature-QXP5H83UIL)

The top bar pictures from Unicorn Dream up to Pirate Cove are drawn for Kopermail.
