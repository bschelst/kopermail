// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The questions before Send: no subject, or the text talks about a file that is not
//! there.

use lang::{tk, tr};
/// Only what was written now, the quoted mail under a reply is cut off.
pub(super) fn own_part(text: &str) -> &str {
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if quote_line(line) {
            return &text[..at];
        }
        at += line.len();
    }
    text
}

/// The first line of a quoted mail: outlook's line, an original message head or `>`.
pub(super) fn quote_line(line: &str) -> bool {
    let t = line.trim();
    t.starts_with("________________")
        || crate::spell::original_line(t)
        || t.starts_with('>')
}

/// "see the attached file", "in de bijlage", "im Anhang", "ci-joint" and the like.
pub(super) fn mentions_attachment(text: &str) -> bool {
    let own = own_part(text);
    // no spaces between chinese and japanese words
    if ["附件", "添付", "別添"].iter().any(|w| own.contains(w)) {
        return true;
    }
    let words: Vec<String> = own
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        // the turkish İ becomes a i with a loose dot behind it, that dot goes off
        .map(|w| w.to_lowercase().replace('\u{307}', ""))
        .collect();
    // "ekte" is turkish for "in the attachment", but in norwegian it means real
    let turkish = lang::current() == "tr" || own.contains(['ı', 'ğ', 'ş', 'İ']);
    let one = |w: &str| {
        w.starts_with("attach")
            || w == "enclosed"
            || w.starts_with("bijlage")
            || w == "bijgevoegd"
            || w.starts_with("anhang")
            || w == "anbei"
            || w.starts_with("angehängt")
            || w.starts_with("adjunt")
            || w.starts_with("anexad")
            || matches!(w, "anexo" | "anexos" | "anexa" | "anexas")
            || matches!(w, "allegato" | "allegati" | "allegata" | "allegate" | "allego" | "alleghiamo")
            // polish and russian put an ending on it
            || w.starts_with("załącz")
            || w.starts_with("вложени")
            || w.starts_with("прикрепил")
            || w.starts_with("приложил")
            || w.starts_with("прикреплен")
            || w.starts_with("прикреплён")
            || matches!(w, "прикрепляю" | "прикрепляем" | "прилагаю" | "прилагаем" | "прилагается" | "прилагаются")
            || ["вкладенн", "прикріпл", "прикріпи"].iter().any(|s| w.starts_with(s))
            || matches!(w, "вкладаю" | "вкладаємо" | "долучаю" | "долучаємо" | "долучено")
            || ["přílo", "přiložen", "přiložil"].iter().any(|s| w.starts_with(s))
            || matches!(w, "přikládám" | "přikládáme")
            || ["bifoga", "bilaga", "bilagor", "vedhæft", "vedlagt", "vedlæg", "vedleg"].iter().any(|s| w.starts_with(s))
            || matches!(w, "bilag" | "bilaget" | "bilagene")
            || matches!(w, "ekteki" | "ektedir" | "ekli" | "eklidir" | "ilişikte")
            || (turkish && w == "ekte")
    };
    // french needs two words, "joint" alone is also english. norwegian "legger ved" too
    let two = |a: &str, b: &str| {
        (matches!(a, "pièce" | "pièces" | "piece" | "pieces" | "ci")
            && matches!(b, "joint" | "jointe" | "jointes" | "joints"))
            || (matches!(a, "legger" | "legge" | "lagt") && b == "ved")
            || (a.starts_with("вкладен") && b.starts_with("файл"))
    };
    words.iter().any(|w| one(w)) || words.windows(2).any(|p| two(&p[0], &p[1]))
}

/// What to ask before sending, empty when all is fine.
pub(super) fn send_warnings(subject: &str, text: &str, has_files: bool) -> Vec<&'static str> {
    let mut out = Vec::new();
    if subject.trim().is_empty() {
        out.push(tr!("This mail has no subject."));
    }
    if !has_files && mentions_attachment(text) {
        out.push(tr!("The text mentions an attachment, but no file is attached."));
    }
    out
}

pub(super) const QUOTE_READABLE: &str = tk!("The mail in the quote came in encrypted. Without Encrypt \
     everybody on the way can read it, your mail provider too.");

/// The same for what Encrypt does not hide.
pub(super) fn seal_warnings(d: &mail::Draft) -> Vec<&'static str> {
    let mut out = Vec::new();
    if d.sealed_quote && !d.encrypts() {
        out.push(lang::text(QUOTE_READABLE));
    }
    if d.encrypts() && !d.bcc.is_empty() {
        out.push(
            tr!("An encrypted mail says for which keys it is, so the others can find out who is in Bcc. \
             Send those people their own mail if nobody may know."),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_attachment_words() {
        assert!(mentions_attachment("See the attached file"));
        assert!(mentions_attachment("Attachment: report"));
        assert!(mentions_attachment("Zie de bijlage."));
        assert!(mentions_attachment("in de bijlagen vind je"));
        assert!(mentions_attachment("Het contract is bijgevoegd"));
        assert!(!mentions_attachment("Just a short note"));
        // part of an other word is no match
        assert!(!mentions_attachment("nobijlage reattach"));
        assert!(mentions_attachment("Die Rechnung ist im Anhang"));
        assert!(mentions_attachment("Anbei das Protokoll"));
        assert!(mentions_attachment("Veuillez trouver ci-joint le contrat"));
        assert!(mentions_attachment("voir la pièce jointe"));
        assert!(mentions_attachment("Te envío el archivo adjunto"));
        assert!(mentions_attachment("in allegato il file"));
        assert!(mentions_attachment("Segue em anexo o relatório"));
        assert!(mentions_attachment("W załączniku przesyłam umowę"));
        assert!(mentions_attachment("Договор во вложении"));
        assert!(mentions_attachment("Прилагаем счёт"));
        assert!(mentions_attachment("Прилагаю отчёт"));
        assert!(mentions_attachment("Я прикрепил файл"));
        assert!(mentions_attachment("Ti allego il documento"));
        assert!(!mentions_attachment("вложенный список"));
        assert!(!mentions_attachment("Хорошо\n-----Исходное сообщение-----\nсм. вложение"));
        assert!(mentions_attachment("请查看附件。"));
        assert!(!mentions_attachment("好的\n-----邮件原件-----\n请查看附件"));
        assert!(!mentions_attachment("the allegations were denied"));
        assert!(mentions_attachment("Please find enclosed the offer"));
        // joint alone is english, no file meant
        assert!(!mentions_attachment("a joint venture"));
    }

    #[test]
    fn finds_attachment_words_in_the_newer_languages() {
        for yes in [
            "Договір у вкладенні", "Дивіться вкладений файл", "Прикріплюю файл", "Долучаю рахунок",
            "Smlouva je v příloze", "V přiloženém souboru", "Přikládám fakturu",
            "Jag bifogar avtalet", "Se bilagan", "Jeg har vedhæftet filen", "Vedlagt finder du aftalen",
            "Se vedlegget", "Jeg legger ved rapporten", "Se bilag 2",
            "Sözleşmeyi ekte bulabilirsiniz. Saygılarımla", "Ekteki dosyaya bakın", "İlişikte faturayı bulabilirsiniz", "FATURA EKLİDİR", "ekli dosya",
            "添付ファイルをご確認ください", "資料を別添します",
        ] {
            assert!(mentions_attachment(yes), "{yes}");
        }
        for no in [
            "Відкрий нову вкладку", "Я долучений до проєкту", "вкладені папки", "při té příležitosti", "Jag tar bilen", "vedlikehold av bygget",
            "Hyggelig å bo ved sjøen", "Det er ekte gull", "Ekim ayında ekip toplanıyor", "おはようございます",
            "Ok\n-----Původní zpráva-----\nviz příloha",
        ] {
            assert!(!mentions_attachment(no), "{no}");
        }
    }

    #[test]
    fn quoted_mail_does_not_count() {
        let t = "Thanks!\n\n________________________________\nFrom: x\nSee attachment\n";
        assert_eq!(own_part(t), "Thanks!\n\n");
        assert!(!mentions_attachment(t));
        assert!(!mentions_attachment("ok\n> the attached file\n"));
    }

    #[test]
    fn a_quote_that_was_encrypted_and_bcc_are_asked() {
        let mut d = mail::Draft { sealed_quote: true, ..Default::default() };
        assert_eq!(seal_warnings(&d), [QUOTE_READABLE]);
        d.pgp = Some(mail::PgpMode::Sign);
        assert_eq!(seal_warnings(&d), [QUOTE_READABLE], "signed is still readable");
        d.pgp = Some(mail::PgpMode::Encrypt);
        assert!(seal_warnings(&d).is_empty());
        d.bcc.push("boss@x.com".into());
        assert_eq!(seal_warnings(&d).len(), 1);
        d.pgp = None;
        d.sealed_quote = false;
        assert!(seal_warnings(&d).is_empty(), "not encrypted: bcc is hidden by the server");
    }

    #[test]
    fn warnings() {
        assert_eq!(send_warnings("Hi", "hello", false).len(), 0);
        assert_eq!(send_warnings("  ", "hello", false).len(), 1);
        assert_eq!(send_warnings("Hi", "see attached", false).len(), 1);
        assert_eq!(send_warnings("Hi", "see attached", true).len(), 0);
        assert_eq!(send_warnings("", "see bijlage", false).len(), 2);
    }
}
