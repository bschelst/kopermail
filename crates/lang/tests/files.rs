// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Checks the files in locales/. en.json is made from the code: after a new or changed text
//! run `UPDATE_LOCALES=1 cargo test -p lang`, that also takes texts out that are gone.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use proc_macro2::{TokenStream, TokenTree};

type Texts = BTreeMap<String, String>;

const FORMS: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];
const NAME_KEY: &str = "_language_name";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// The literals right after `n` commas in a macro call.
fn literal(args: &[TokenTree], n: usize) -> Option<String> {
    let part = args.split(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == ',')).nth(n)?;
    let [TokenTree::Literal(l)] = part else { return None };
    syn::parse_str::<syn::LitStr>(&l.to_string()).ok().map(|s| s.value())
}

/// Every tr!, tk!, trc! and trn! in there, also the ones inside an other macro.
fn collect(tokens: TokenStream, texts: &mut Texts) {
    let t: Vec<TokenTree> = tokens.into_iter().collect();
    for (i, tree) in t.iter().enumerate() {
        if let TokenTree::Group(g) = tree {
            collect(g.stream(), texts);
        }
        let TokenTree::Ident(name) = tree else { continue };
        let (Some(TokenTree::Punct(p)), Some(TokenTree::Group(g))) = (t.get(i + 1), t.get(i + 2)) else { continue };
        if p.as_char() != '!' {
            continue;
        }
        let args: Vec<TokenTree> = g.stream().into_iter().collect();
        if name == "tr" || name == "tk" {
            // a const can have a "context|text" too, for text_in
            texts.extend(literal(&args, 0).map(|k| (k.clone(), if name == "tk" { k.split_once('|').map_or(k.clone(), |(_, t)| t.to_owned()) } else { k.clone() })));
        } else if name == "trc" {
            let key = literal(&args, 0).expect("trc! with a text");
            let shown = key.split_once('|').expect("trc!(\"context|text\")").1.to_owned();
            texts.insert(key, shown);
        } else if name == "trn" {
            // the number can have commas of its own only inside ( ), that is one token
            let one = literal(&args, 1).expect("trn!(n, \"one\", \"many\")");
            let many = literal(&args, 2).expect("trn!(n, \"one\", \"many\")");
            texts.insert(format!("{many}_one"), one);
            texts.insert(format!("{many}_other"), many);
        }
    }
}

/// What the code asks for.
fn wanted() -> Texts {
    let mut files = Vec::new();
    for e in std::fs::read_dir(root().join("crates")).unwrap() {
        let p = e.unwrap().path();
        // the tests of this crate have texts that are not real
        if p.join("src").is_dir() && !p.ends_with("lang") {
            sources(&p.join("src"), &mut files);
        }
    }
    let mut texts = Texts::from([(NAME_KEY.to_owned(), "English".to_owned())]);
    for f in files {
        let src = std::fs::read_to_string(&f).unwrap();
        if ["tr!(", "tk!(", "trc!(", "trn!("].iter().any(|m| src.contains(m)) {
            collect(src.parse().unwrap_or_else(|e| panic!("{}: {e}", f.display())), &mut texts);
        }
    }
    texts
}

fn languages() -> Vec<(String, PathBuf)> {
    let mut list: Vec<_> = std::fs::read_dir(root().join("locales"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| (p.file_stem().unwrap().to_str().unwrap().to_owned(), p))
        .collect();
    list.sort();
    list
}

fn read(path: &Path) -> Texts {
    let text = std::fs::read_to_string(path).unwrap();
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{} can not be read: {e}", path.display()))
}

fn write(path: &Path, texts: &Texts) {
    std::fs::write(path, serde_json::to_string_pretty(texts).unwrap() + "\n").unwrap();
}

/// "Mails_few" belongs to "Mails", when that is a text with a number.
fn base<'a>(key: &'a str, en: &Texts) -> Option<&'a str> {
    let (base, form) = key.rsplit_once('_')?;
    (FORMS.contains(&form) && en.contains_key(&format!("{base}_other"))).then_some(base)
}

/// The {names} in a text.
fn names(text: &str) -> BTreeSet<&str> {
    text.split('{').skip(1).filter_map(|s| Some(s.split_once('}')?.0)).collect()
}

/// What is wrong in the file of one language.
fn faults(en: &Texts, own: &Texts) -> Vec<String> {
    let mut out = Vec::new();
    for (key, text) in own {
        let plural = base(key, en);
        let Some(english) = plural.map_or_else(|| en.get(key), |b| en.get(&format!("{b}_other"))) else {
            out.push(format!("{key:?} is not a text of the app"));
            continue;
        };
        // not translated yet, shows in english
        if text.trim().is_empty() {
            continue;
        }
        let (want, got) = (names(english), names(text));
        // "one mail" without the number is fine
        let fine = got == want || (plural.is_some() && got.iter().chain(&["n"]).copied().collect::<BTreeSet<_>>() == want);
        if !fine {
            out.push(format!("{key:?}: needs {want:?} but has {got:?}"));
        }
        if text.contains(['\n', '\r', '\t', '\u{202a}', '\u{202b}', '\u{202d}', '\u{202e}', '\u{2066}', '\u{2067}'])
            && !english.contains('\n')
        {
            out.push(format!("{key:?}: has a line end, tab or hidden character"));
        }
    }
    out
}

#[test]
fn the_files_fit_the_code() {
    let want = wanted();
    let en_path = root().join("locales/en.json");
    if std::env::var_os("UPDATE_LOCALES").is_some() {
        write(&en_path, &want);
        for (_, path) in languages().iter().filter(|(c, _)| c != "en") {
            let own = read(path);
            let left = own.into_iter().filter(|(k, _)| want.contains_key(k) || base(k, &want).is_some()).collect();
            write(path, &left);
        }
    }
    let en = read(&en_path);
    let new: Vec<_> = want.iter().filter(|(k, v)| en.get(*k) != Some(v)).map(|(k, _)| k).collect();
    let gone: Vec<_> = en.keys().filter(|k| !want.contains_key(*k)).collect();
    assert!(
        new.is_empty() && gone.is_empty(),
        "locales/en.json is not up to date, run: UPDATE_LOCALES=1 cargo test -p lang\nnew: {new:#?}\ngone: {gone:#?}"
    );
    let mut wrong = Vec::new();
    for (code, path) in languages().into_iter().filter(|(c, _)| c != "en") {
        let own = read(&path);
        wrong.extend(faults(&en, &own).into_iter().map(|f| format!("{code}.json: {f}")));
        let done = own.values().filter(|t| !t.trim().is_empty()).count();
        println!("{code}: {done} of {} texts", en.len());
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn finds_the_texts_and_the_faults() {
    let mut t = Texts::new();
    let code = r#"fn f() { x(vec![tr!("A \"b\""), tr!("{n} c", n = g(1, 2))]); trc!("folder|Archive");
        trn!(l.len(), "{n} mail", "{n} mails"); tr!(dynamic); not_tr("no"); }"#;
    collect(code.parse().unwrap(), &mut t);
    assert_eq!(t.keys().collect::<Vec<_>>(), ["A \"b\"", "folder|Archive", "{n} c", "{n} mails_one", "{n} mails_other"]);
    assert_eq!(t["folder|Archive"], "Archive");
    let own = |k: &str, v: &str| faults(&t, &Texts::from([(k.to_owned(), v.to_owned())]));
    assert!(own("{n} c", "c {n}").is_empty());
    assert!(own("{n} c", "").is_empty(), "not translated yet");
    assert!(own("{n} mails_few", "{n} maile").is_empty());
    assert!(own("{n} mails_one", "een mail").is_empty());
    assert_eq!(own("{n} c", "c").len(), 1);
    assert_eq!(own("{n} c", "c {m}").len(), 1);
    assert_eq!(own("{n} mails_one", "{m} mail").len(), 1);
    assert_eq!(own("nothing", "niets").len(), 1);
    assert_eq!(own("nothing", "").len(), 1, "a typo in the key, also when it is empty");
    assert_eq!(own("folder|Archive", "Arch\u{202e}ief").len(), 1);
}
