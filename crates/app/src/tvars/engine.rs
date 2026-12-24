// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Reads a template and fills in the variables, see the module above.

use chrono::{Datelike as _, Timelike as _};

use super::text::{
    date, date_format, day_name, escape, greeting, split_name, strip_subject, strip_tags, time,
    unescape,
};
use super::scan;
use super::{CURSOR, Ctx, Expanded, MAX_DEPTH, Mode, Person, Priority};

/// most bytes a filled in template may get (a {{KM_Template}} loop or a huge quote)
const MAX_OUT: usize = 4 * 1024 * 1024;

/// {{KM_If}} inside {{KM_If}}, deeper stays as text. Every level reads its rest again
const MAX_NESTED_IF: u8 = 16;

/// most bytes looked at for one template, all ifs and named templates together
const MAX_WORK: usize = 64 * 1024 * 1024;

pub(super) struct Engine<'a> {
    nested: u8,
    work: usize,
    ctx: &'a Ctx,
    mode: Mode,
    out: String,
    cursor: bool,
    priority: Option<Priority>,
}

fn people_list(list: &[Person]) -> String {
    list.iter()
        .map(|p| {
            if p.name.is_empty() || p.name == p.addr {
                p.addr.clone()
            } else {
                format!("{} <{}>", p.name, p.addr)
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn domain(addr: &str) -> String {
    addr.rsplit_once('@')
        .map(|(_, d)| d.to_owned())
        .unwrap_or_default()
}

impl<'a> Engine<'a> {
    pub(super) fn new(ctx: &'a Ctx, mode: Mode) -> Self {
        Self {
            nested: 0,
            work: 0,
            ctx,
            mode,
            out: String::new(),
            cursor: false,
            priority: None,
        }
    }

    pub(super) fn finish(self) -> Expanded {
        Expanded {
            cursor: self.cursor && self.out.contains(CURSOR),
            text: self.out,
            priority: self.priority,
        }
    }

    fn raw(&mut self, s: &str) {
        if self.out.len() + s.len() <= MAX_OUT {
            self.out.push_str(s);
        }
    }

    /// A value as text: escaped in html, its lines kept.
    fn text(&mut self, s: &str) {
        match self.mode {
            Mode::Plain => self.raw(s),
            Mode::Html => {
                let html = escape(s).replace("\r\n", "\n").replace('\n', "<br>");
                self.raw(&html);
            }
        }
    }

    /// Text as a quote: "> " lines, or a blockquote in html.
    fn quote(&mut self, s: &str) {
        match self.mode {
            Mode::Plain => {
                let q: Vec<String> = s.lines().map(|l| format!("> {l}")).collect();
                self.raw(&q.join("\n"));
            }
            Mode::Html => {
                let lines: Vec<String> = s.lines().map(escape).collect();
                let html = format!(
                    "<blockquote style=\"margin:0 0 0 .8ex;border-left:2px solid #ccc;padding-left:1ex\">{}</blockquote>",
                    lines.join("<br>")
                );
                self.raw(&html);
            }
        }
    }

    /// Run over `src`: copy the text, fill in what is known. `\{{` stays "{{".
    pub(super) fn run(&mut self, src: &str, depth: u8) {
        let mut rest = src;
        self.work = self.work.saturating_add(src.len());
        while let Some(at) = rest.find("{{") {
            if self.work > MAX_WORK {
                break;
            }
            if rest[..at].ends_with('\\') {
                self.raw(&rest[..at - 1]);
                self.raw("{{");
                rest = &rest[at + 2..];
                continue;
            }
            self.raw(&rest[..at]);
            let here = &rest[at..];
            let var = scan::parse(here);
            // one that does not close is searched to the end of the text
            let read = match &var {
                Some(v) => v.len,
                None if scan::has_argument(here) => here.len(),
                None => 0,
            };
            self.work = self.work.saturating_add(read);
            match var {
                // too deep: as text in one go, its inside is not tried again
                Some(var) if var.name == "if" && self.nested >= MAX_NESTED_IF => {
                    self.raw(&here[..var.len]);
                    rest = &here[var.len..];
                }
                Some(var) if self.one(&var, depth) => rest = &here[var.len..],
                // unknown, or not a variable: the text stays as it was
                _ => {
                    self.raw("{{");
                    rest = &here[2..];
                }
            }
        }
        self.raw(rest);
    }

    /// One variable; false for an unknown one.
    fn one(&mut self, var: &scan::Var, depth: u8) -> bool {
        if var.name == "if" {
            return var.colons && self.if_var(&var.args, depth);
        }
        // {{KM_Signature:"Name"}} may have the colon form too, one part only
        let named_sig = var.name == "signature" && var.args.len() == 1;
        if (var.colons && !named_sig) || var.args.len() > 1 {
            return false;
        }
        let arg = var.args.first().map(|a| match self.mode {
            Mode::Html => unescape(a),
            Mode::Plain => a.clone(),
        });
        self.known(&var.name, arg.as_deref(), depth)
    }

    /// {{KM_If:"cond":"then":"else"}}, the else may be left out.
    fn if_var(&mut self, parts: &[String], depth: u8) -> bool {
        if parts.len() < 2 {
            return false;
        }
        let cond = {
            let mut e = Engine::new(self.ctx, self.mode);
            e.nested = self.nested + 1;
            e.work = self.work;
            e.run(&parts[0], depth);
            self.work = e.work;
            let c = e.finish();
            !strip_tags(&c.text).replace(CURSOR, "").trim().is_empty()
        };
        let pick = if cond { parts.get(1) } else { parts.get(2) };
        if let Some(p) = pick {
            self.nested += 1;
            self.run(p, depth);
            self.nested -= 1;
        }
        true
    }

    /// Fill in one known variable; false when the name is not known.
    fn known(&mut self, name: &str, arg: Option<&str>, depth: u8) -> bool {
        let c = self.ctx;
        let o = c.orig.as_ref();
        let first_to = c.to.first().cloned().unwrap_or_default();
        let to_names = || split_name(&first_to.name, &first_to.addr);
        let from = o.map(|o| o.from.clone()).unwrap_or_default();
        let from_names = || split_name(&from.name, &from.addr);
        let value: String = match name {
            "date" => date(&c.now, c.date_style),
            "time" => time(&c.now, c.h12),
            "dayofweek" => day_name(&c.now, c.lang).to_owned(),
            "year" => c.now.year().to_string(),
            "week" => c.now.iso_week().week().to_string(),
            "dateformat" => date_format(&c.now, arg.unwrap_or("dd-MM-yyyy"), c.lang),
            "odate" => o
                .and_then(|o| o.received)
                .map(|t| date(&t, c.date_style))
                .unwrap_or_default(),
            "otime" => o
                .and_then(|o| o.received)
                .map(|t| time(&t, c.h12))
                .unwrap_or_default(),
            "ofromname" => {
                if from.name.is_empty() {
                    from.addr.clone()
                } else {
                    from.name.clone()
                }
            }
            "ofromfname" => from_names().0,
            "ofromlname" => from_names().1,
            "ofromaddr" => from.addr.clone(),
            "ofromdomain" => domain(&from.addr),
            "toname" => {
                if first_to.name.is_empty() {
                    first_to.addr.clone()
                } else {
                    first_to.name.clone()
                }
            }
            "tofname" => to_names().0,
            "tolname" => to_names().1,
            "toaddr" => first_to.addr.clone(),
            "tolist" => people_list(&c.to),
            "cclist" => people_list(&c.cc),
            "myname" => c.me.name.clone(),
            "myfname" => split_name(&c.me.name, "").0,
            "myaddr" => c.me.addr.clone(),
            "mytitle" => c.me.title.clone(),
            "mycompany" => c.me.company.clone(),
            "myphone" => c.me.phone.clone(),
            "abtofname" => self.book(&first_to).0,
            "abtolname" => self.book(&first_to).1,
            "abofromfname" => self.book(&from).0,
            "abofromlname" => self.book(&from).1,
            "subj" => strip_subject(o.map_or(c.subject.as_str(), |o| o.subject.as_str())),
            "osubject" => o.map(|o| o.subject.clone()).unwrap_or_default(),
            "text" => o.map(|o| o.text.clone()).unwrap_or_default(),
            "attachnames" => o.map(|o| o.attach_names.join(", ")).unwrap_or_default(),
            "msgsize" => o
                .filter(|o| o.size > 0)
                .map(|o| crate::settings::human_size(o.size))
                .unwrap_or_default(),
            "clipboard" => c.clipboard.clone(),
            "accountname" => c.account.clone(),
            "greeting" => greeting(c.now.hour(), c.lang).to_owned(),
            "cookie" => self.cookie(arg),
            // the ones that do something else than text
            "quotes" => {
                let q = match arg {
                    Some(a) => a.to_owned(),
                    None => o.map(|o| o.text.clone()).unwrap_or_default(),
                };
                if !q.is_empty() {
                    self.quote(&q);
                }
                return true;
            }
            "cursor" => {
                if !self.cursor {
                    self.cursor = true;
                    self.out.push(CURSOR);
                }
                return true;
            }
            "signature" => {
                // a name: that signature (also when it is for an other account, it
                // was asked for by name), unknown name gives nothing
                let sig = match arg.map(str::trim) {
                    Some(name) => c
                        .signatures
                        .iter()
                        .find(|(n, _)| n.trim().eq_ignore_ascii_case(name))
                        .map(|(_, b)| b.clone())
                        .unwrap_or_default(),
                    None => c.signature.clone(),
                };
                match self.mode {
                    Mode::Html => self.raw(&sig),
                    Mode::Plain => self.raw(&strip_tags(&sig)),
                }
                return true;
            }
            "template" => {
                self.template(arg, depth);
                return true;
            }
            "priority" => {
                self.priority = match arg.map(|a| a.trim().to_ascii_lowercase()).as_deref() {
                    Some("high") => Some(super::Priority::High),
                    Some("low") => Some(super::Priority::Low),
                    Some("normal") => Some(super::Priority::Normal),
                    _ => self.priority,
                };
                return true;
            }
            "blank" => {
                match self.mode {
                    Mode::Plain => self.raw("\n"),
                    Mode::Html => self.raw("<br>"),
                }
                return true;
            }
            "clear" => {
                self.out.clear();
                self.cursor = false;
                return true;
            }
            _ => return false,
        };
        self.text(&value);
        true
    }

    /// First and last name from the address book, else from the display name.
    fn book(&self, p: &Person) -> (String, String) {
        let addr = p.addr.to_ascii_lowercase();
        let hit = (!addr.is_empty())
            .then(|| self.ctx.book.iter().find(|(a, _, _)| *a == addr))
            .flatten()
            .filter(|(_, f, l)| !f.is_empty() || !l.is_empty());
        match hit {
            Some((_, f, l)) => (f.clone(), l.clone()),
            None => split_name(&p.name, &p.addr),
        }
    }

    /// A random line of the own quotes, or of a text file.
    fn cookie(&self, path: Option<&str>) -> String {
        let text = match path {
            Some(p) => self
                .ctx
                .read_file
                .as_ref()
                .and_then(|read| read(p))
                .unwrap_or_default(),
            None => self.ctx.cookies.clone(),
        };
        let lines: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if lines.is_empty() {
            return String::new();
        }
        lines[(self.ctx.seed % lines.len() as u64) as usize].to_owned()
    }

    /// {{KM_Template="name"}}: that template filled in here, 3 deep at most.
    fn template(&mut self, name: Option<&str>, depth: u8) {
        let Some(name) = name.map(str::trim) else {
            return;
        };
        if depth + 1 >= MAX_DEPTH {
            return;
        }
        let Some(body) = self
            .ctx
            .templates
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, b)| b.clone())
        else {
            return;
        };
        let body = match self.mode {
            Mode::Html => body,
            Mode::Plain => strip_tags(&body),
        };
        self.run(&body, depth + 1);
    }
}
