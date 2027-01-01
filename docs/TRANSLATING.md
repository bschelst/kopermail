# Translating Kopermail

Every language is one file in `locales/`, for example `locales/nl.json` for Dutch. You need no
Rust for it, only a text editor.

A file does not have to be complete. A text that is missing or empty shows in English.

A language of a region (`nl-BE.json`, Flemish) only needs the texts that are different: the rest
comes from the main language (`nl.json`). West Flemish (`vls.json`) takes the rest from Flemish.

## Improve a language

1. Open the file of your language in `locales/` on GitHub and press the pencil.
2. Change the text on the right side, never the one on the left.
3. Send it as a pull request. The checks tell you when something is wrong.

```json
"New mail": "Nieuwe mail",
```

## Add a language

1. Copy `locales/en.json` to a new file with the code of the language, like `fr.json` or
   `pt-BR.json`.
2. Set `_language_name` to the name of the language in the language itself ("Français").
3. Translate what you want, and remove the lines you did not do.

The app finds the new file by itself. Only for the names of days and months it sometimes needs to
know the country of the language. The check then says "add its country to COUNTRY", a small
change in `crates/lang/src/lib.rs`. Mention it in the pull request when you want us to do that.

## Rules

- A word between `{ }` is filled in by the app: `"Search results ({n})"`. Keep it exactly as it
  is, but put it where your language wants it.
- Keep `...`, `…` and a space at the start or the end.
- Buttons have little room. Take the short word when there are two.
- Names stay as they are: Kopermail, Outlook, OneDrive, IMAP.

## Texts with a number

A text with a number has more than one line, the end of the key says which:

```json
"{n} mails_one": "{n} mail",
"{n} mails_other": "{n} mails",
```

Some languages need more of them. Polish for example uses `_one`, `_few`, `_many` and `_other`.
Add the lines your language needs, with the same start of the key.

## Try it

`cargo test -p lang` checks all files. `cargo run -p app -- --demo --demo-lang=fr` starts the
app with made-up mail in your language.

## For who changes the code

Put a text for the screen in `tr!("...")`, or `trn!(n, "{n} mail", "{n} mails")` with a number.
Then run `UPDATE_LOCALES=1 cargo test -p lang`, that writes `locales/en.json` again.
