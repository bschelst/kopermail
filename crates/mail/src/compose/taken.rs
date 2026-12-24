// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! Files of the original the user took off a forward. createforward puts every file of
//! the original on the new draft, also these: they go off again before anything is sent.

use super::*;

/// Puts the files of `draft.taken_off` on the remove list of a new forward draft. A error
/// when it is not sure which one it is, or when the list can not be read: the mail may
/// not go out with a file the user removed
pub(super) async fn take_off(api: &impl MailApi, r: &mut DraftRef, draft: &Draft) -> Result<()> {
    if draft.taken_off.is_empty() {
        return Ok(());
    }
    // asked again: the list of `create` can have failed, and has no inline ones
    let there: Vec<UploadedAttachment> = crate::attachments::list(api, &r.id)
        .await
        .context("could not check if a removed file is on the new draft")?
        .into_iter()
        .map(super::server::as_uploaded)
        .collect();
    let local = LocalFile::all(&draft.attachments, ItemCopies::of(draft));
    for u in picked(&there, &draft.taken_off, &local)? {
        tracing::info!("compose: {:?} was taken off, it goes off the new draft too", u.name);
        r.remove.push(u.id.clone());
        r.removed.push(u);
    }
    Ok(())
}

/// The entries to delete. Several with the same name: only when each one is a removed
/// file or a file we have here, that last one goes up again by its content
pub(super) fn picked(
    there: &[UploadedAttachment],
    taken: &[LocalFile],
    local: &[LocalFile],
) -> Result<Vec<UploadedAttachment>> {
    let mut out: Vec<UploadedAttachment> = Vec::new();
    for t in taken {
        let mut hits: Vec<&UploadedAttachment> = there.iter().filter(|u| u.stands_for(t)).collect();
        let by_size = !hits.is_empty();
        if !by_size {
            // the size of the server is not always the one of the file
            hits = there.iter().filter(|u| clean_file_name(&u.name) == t.name).collect();
        }
        if hits.len() > 1 {
            let known: Vec<LocalFile> = taken
                .iter()
                .chain(local.iter().filter(|l| l.kind != CopyKind::Own))
                .filter(|l| l.name == t.name)
                .cloned()
                .collect();
            // one of a other size does not stand for a hit, that one would be lost
            let sure = if by_size {
                pairs(&hits, &known).iter().all(Option::is_some)
            } else {
                known.len() >= hits.len()
            };
            if !sure {
                bail!(
                    "it is not clear which file {:?} was removed, remove all files with that name and add the right one again",
                    t.name
                );
            }
        }
        for u in hits {
            if !out.iter().any(|o| o.id == u.id) {
                out.push(u.clone());
            }
        }
    }
    Ok(out)
}
