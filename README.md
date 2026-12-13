<p align="center">
  <img src="assets/icons/kopermail.svg" width="112" alt="Kopermail logo">
</p>

<h1 align="center">Kopermail</h1>

<p align="center">
  A fast, native mail client for Microsoft 365, Outlook.com, Gmail, imap and pop3, written in Rust.
</p>

<p align="center">
  <a href="https://github.com/bschelst/kopermail/actions/workflows/test.yml"><img src="https://github.com/bschelst/kopermail/actions/workflows/test.yml/badge.svg" alt="Tests"></a>
  <a href="https://github.com/bschelst/kopermail/releases"><img src="https://img.shields.io/github/v/release/bschelst/kopermail?include_prereleases&label=release&color=c0652e" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-c0652e" alt="License GPL-3.0"></a>
  <img src="https://img.shields.io/badge/platform-Linux%20%7C%20Windows%20%7C%20macOS-555" alt="Platforms">
</p>

<p align="center">
  <a href="https://kopermail.com"><img src="https://img.shields.io/badge/Visit-kopermail.com-c0652e?style=for-the-badge" alt="Visit kopermail.com"></a>
</p>

Kopermail is a desktop mail client that looks and works like Outlook on the web, without
living in a browser tab. Your mail sits in an encrypted local cache, so it opens straight away
and stays readable offline.

It signs in to Microsoft the same way you do: through a Chromium-based browser that Kopermail
starts and drives itself. So there is no app registration in your tenant, no admin consent, and
Kopermail never sees your password. If you are looking for Teams in Rust, there is the
[rusty-teams](https://github.com/danieldaeschle/rusty-teams) project.

## At a glance

<table>
  <tr>
    <td width="33%" valign="top">
      <b>Works like Outlook</b><br>
      <sub>Focused and Other, conversations, categories, flags, snooze and a columns layout, as you know them from Outlook.</sub>
    </td>
    <td width="33%" valign="top">
      <b>No app registration</b><br>
      <sub>Signs in through a browser it drives itself. No admin consent in your tenant, and it never sees your password.</sub>
    </td>
    <td width="33%" valign="top">
      <b>Encrypted and offline</b><br>
      <sub>Mail lives in a SQLCipher cache with its key in the system keyring. It opens at once, also without network.</sub>
    </td>
  </tr>
  <tr>
    <td valign="top">
      <b>All your accounts</b><br>
      <sub>Microsoft 365, Outlook.com, Gmail, imap and pop3 side by side, shared mailboxes included.</sub>
    </td>
    <td valign="top">
      <b>More than mail</b><br>
      <sub>Calendar, People, To Do and OneDrive in the same window.</sub>
    </td>
    <td valign="top">
      <b>Signed and encrypted</b><br>
      <sub>S/MIME and PGP: sign what you send, read signed and encrypted mail. S/MIME also encrypts.</sub>
    </td>
  </tr>
  <tr>
    <td valign="top">
      <b>Your old archives</b><br>
      <sub>Open Outlook .pst files read-only, export folders to .mbox.</sub>
    </td>
    <td valign="top">
      <b>Company PC or phone as gateway</b><br>
      <sub>When your company only trusts its own devices, <code>kopermail-gateway</code> runs the session there, also as an Android app.</sub>
    </td>
    <td valign="top">
      <b>AI on your terms</b><br>
      <sub>Summaries and draft replies through a command-line tool you pick. A local MCP server can only propose drafts.</sub>
    </td>
  </tr>
  <tr>
    <td valign="top">
      <b>In the terminal too</b><br>
      <sub><code>kopermail-tui</code>: mail, calendar, contacts and To Do with the keyboard, the same accounts and gateways.</sub>
    </td>
    <td valign="top">
      <b>Your phone as gateway</b><br>
      <sub>The Android app holds the company session. Pause it on mobile data, start it after a reboot, lock it with your fingerprint.</sub>
    </td>
    <td valign="top">
      <b>Trackers and phishing</b><br>
      <sub>Spy pixels out, tracking out of links, warnings for misleading links and look-alike senders.</sub>
    </td>
  </tr>
  <tr>
    <td colspan="3" valign="top">
      <b>New: add-ons and themes</b><br>
      <sub>Settings &gt; Add-ons installs themes with one click: colours and pictures for every part of the window. Nine themes to start with, from northern lights to kittens. A theme holds no code.</sub>
    </td>
  </tr>
</table>

<p align="right"><sub>Everything else is in the <a href="#features">full feature list</a>.</sub></p>

<p align="center">
  <img src="docs/screenshots/main.png" width="860" alt="The main window: folders, the message list and a mail in the reading pane">
</p>
<p align="center">
  <img src="docs/screenshots/compose.png" width="860" alt="Writing a mail: the people as tokens in To and Cc, the big Send button and the work hours suggestion">
</p>
<p align="center">
  <img src="docs/screenshots/statistics.png" width="860" alt="The statistics page: the local size of every account, then the totals over all accounts">
</p>
<p align="center">
  <img src="docs/screenshots/themes.png" width="860" alt="Six themes from the gallery: Desert Dusk, Sakura Mist, Deep Ocean, Alpine Morning, Midnight Forest and Kitten Blush">
</p>
<p align="center"><sub>Screenshots from <code>kopermail --demo</code>, with made-up mail.</sub></p>

## Features

### Mail

- Focused and Other, with an "Other mails" line in Focused
- New mail on imap accounts shows at once with IMAP IDLE (Settings > Mail, on by default),
  servers without IDLE keep the timed checks
- Translate an open mail with DeepL or your own LibreTranslate server (off by default, the key
  stays in the keyring and the text only goes out when you click Translate)
- Focused and Other for imap, pop3 and Gmail too, decided on this computer: list and
  newsletter headers, bulk and auto mail and no-reply senders go to Other, people in your
  contacts, people you wrote to and replies in your threads stay in Focused. "Always move to
  Focused" or "Always move to Other" in the right-click menu, and a switch per account in
  Settings > Mail
- Conversations fold into their newest mail. Click the count to open them under it, indented
  and newest first, with your own replies from Sent Items in between
- Date groups, sender photos, and icons for attachments, @mentions, importance, replied and forwarded
- A small picture under the row when a mail has a photo attached
- Sort by date, sender, subject or size, and filter on unread, flagged, attachments and more
- Filter in the right click menu of a mail, or under the Filter button above the list, shows
  only the mails from that sender or with that subject. It looks through the whole folder, and
  Show all mails or another folder ends it
- Two list layouts: a compact one, and columns like Outlook on the desktop (importance, type,
  attachment, From, Subject, Received, Size, Categories, Flag). Drag a border to resize a
  column, drag a header to move it, click it to sort
- Buttons on the row under the mouse: read or unread, flag, delete, and a category square in
  the columns layout
- Pick more mails with check boxes or Ctrl+A, drag them to a folder
- Page Up, Page Down, Home and End move through the message list, and the list scrolls along
  with the selected mail
- Flag and complete, categories, pin, snooze, archive, move, sweep, report as junk
- Block sender... in the right click menu of a mail: a rule sends their mail to Junk from now
  on, and their mails in the open folder go there at once. On the server for Microsoft 365, in
  Kopermail for imap, pop3 and Gmail. It is a normal rule, so it shows on the Rules page
- Ignore conversation..., like Outlook: the mails of the conversation go to Deleted Items and new
  mail of it goes there too. Your sent mail, drafts and what is in Archive or Junk stay. Stop
  ignoring conversation on one of its mails takes it off the list
- Quick steps on the Home ribbon (done, flag and read, read and delete) and Mark all as read
- Rules on the server: from, sent to, to or cc contains, "I'm in" To or Cc or as the only one,
  subject and body words, with addresses filled in as you type. Create rule... on a mail opens
  a new rule with its sender and subject already in. Then shows the whole folder tree, and New
  folder… makes the folder right there. Run now on a simple rule, or Run rules now, applies it
  to the mail already in the Inbox. A forward is not done again then
- Rules for imap, pop3 and Gmail accounts that run in Kopermail, only while it is open: the
  same conditions, then move, mark as read, flag, category, delete, to Focused or Other and stop
  processing more rules. They run once on each new mail in the Inbox after a sync, offline too
  (the changes wait for the connection), and Run rules now does the whole Inbox. Only mail that
  came in after the first sync of the account counts as new, also after a cache clear. A rule on
  the body or Cc waits until that text is there. A rule on the sender, a delete, or Focused for a
  known person does not act on mail that failed the sender check. Also size bigger or smaller
  than N KB, regex patterns (case-insensitive) and Run on folder or Run for one rule (newest 5000)
- Automatic replies, undo send
- Favorites with All inboxes over every account, the folder tree with counts, new and renamed folders
- Every account has a search button and a + next to its name: the search filters its folder
  tree on a name (handy with many folders), the + makes a new folder. On an account that is
  not open, they open it first
- Sync now in the right click menu of a folder fetches the newest mail of only that folder,
  not the whole mailbox. The status bar says how many came
- Sync by itself every 5, 15, 30 or 60 minutes (Settings > Mail). Next to that an optional quick
  look at only the Inbox every 1, 2 or 3 minutes, for the open account and the ones in the
  background: one call per account, never two at once, and it skips an account while its full
  sync runs. It is always shorter than the sync interval, a shorter sync turns it down or off
- Search folders, kept locally: unread, flagged, important, from certain people, sent to me,
  categorized, larger than a size, older than a date, with attachments, or with certain words
- The In-Place Archive of a Microsoft 365 account, to read (nothing is changed there)
- Hover over a folder or an account for its numbers (mails, unread, cache). The menus of a
  folder and an account also say how much it takes on this computer
- Available offline per folder: every mail of that folder, with its text, pictures and
  attachments up to a size you pick, stays readable without any connection. Cleanup leaves
  these folders alone, and a big folder asks first
- Available offline for a whole account (or a shared mailbox): every folder, also the ones
  that come later. Before it starts you get an estimate of the disk space it will take
- Relabel a folder: your own name for it, only in Kopermail. The server keeps the real one,
  which shows when you hover
- Hide a folder you never use (right-click, Hide folder): it and its subfolders leave the folder
  pane and the Move to lists, but keep syncing and still show up in search. Settings > Account >
  Hidden folders lists every folder with a switch to show it again. Inbox, Sent, Drafts, Deleted,
  Junk, Archive and the Outbox always stay
- The folder menu works like the one in Outlook: change the colour of a folder, pick which
  count it shows (unread, all mails or none), move it to another parent, or move it up and
  down in the list. Colour, count and order stay in Kopermail, a move goes to the server.
  Rename, Move and Delete are greyed out on Inbox, Sent, Drafts and the other
  standard folders

<p align="center">
  <img src="docs/screenshots/folder-menu.png" width="720" alt="The right click menu of a folder: Sync now, New subfolder, Rename, Change colour, Change folder count, Move, Move up, Move down, Available offline and more">
</p>

- Changes made without a connection wait: read, flag, categories, move and delete show at once in the
  list and go to the server when the account is back online, oldest first. The status bar
  says how many wait. Click it for a panel with every waiting change on its own line: what it
  is, the mail, the account, when you made it and why it failed. Each line has Retry and Drop,
  and the bottom has Try all again now and Drop all
- Search the local cache and the server, with operators (see below)
- Find in the open mail (F4): the hits light up, the arrows jump from one to the next
- The old mail under a reply is folded away. The button with the three dots shows it, and find
  opens it too. A mail with answers between the quoted lines, or a forward, stays whole. A switch
  in Settings > Mail turns it off
- Select text in a mail with the mouse or Ctrl+A and copy it. A double click selects a word,
  a triple click the line
- The newest mails, and the ones after the mail you have open, are drawn ahead, so they open at once
- A wide mail (a big table) scrolls sideways in place of being cut off
- Open a mail in its own window, print it, save it as PDF or as `.eml`
- Attachments open with their program or download. Files that can run code (a `.desktop`,
  `.sh`, `.exe` and the like) are only downloaded. After the download the card says so, and
  you open such a file yourself from its folder
- A long attachment name is cut at the start, so the extension and the size stay in view
- Preview of a PDF attachment in the app (double click the card or Preview in its menu): the
  pages scroll, zoom in and out or fit the width, page x of n, Open with program and Save as.
  Pages are drawn by a renderer in Rust in a separate worker process of Kopermail, with a cap on
  its memory and time, only the ones in view. A PDF that hangs or crashes only stops that worker.
  Files over 50 MB, with a password or that it can't read get "This PDF can't be shown here"
  with Open with program. Plain text files (`.txt`, `.log`, `.csv`, up to 16 MB) show in the same
  preview in a fixed width font, without the hidden signs that can turn text around
- Remote pictures stay blocked until you trust the sender
- The sender line keeps the domain of the address whole and cuts the name first, because the
  domain is what gives a fake sender away. Click the sender for a small card with the full
  name and address, to select and copy, with Send mail, Copy address and Add to contacts. On a
  mail that failed the sender check, the card says which domain the mail claims to come from
- A newsletter with a List-Unsubscribe header gets a small Unsubscribe link next to the sender.
  After you confirm, Kopermail does the one-click unsubscribe of RFC 8058 itself (a POST over
  https only, no cookies), or sends the unsubscribe mail from your account, or opens the page of
  the list in your browser. Not on mail in Junk or mail that failed the sender check, because
  there an unsubscribe tells the spammer your address is read. For a mail the question shows
  where it goes, its subject and text, and says so plainly when that is another domain than
  the sender's. In All inboxes it goes from the account the newsletter came to
- A mail that asks for a read receipt shows a bar with Send receipt and Don't send, and it asks
  only once per mail. Settings > Mail picks Ask every time, Never send or Always send. A receipt
  never goes for mail in Junk, for mail that failed the sender check, or by itself when the
  receipt address is not the one the mail came from or the sender check did not pass (most imap
  servers write none, then it asks). The receipt is a standard RFC 8098 report
- Outlook reactions on a mail of a work account show under the date, like 👍 2 ❤️ 1, in the
  emoji style you picked. Hover one to see who reacted. Read only for now: setting a reaction
  is not there yet. Outlook.com, imap and pop accounts have no reactions
- Hover a link wrapped by Safe Links (Microsoft), urldefense (Proofpoint v2 and v3) or the
  Google redirect and the status bar shows the real target, marked as a protected link. The
  right click has Copy link for the real target and Copy protected link. A click still opens
  the wrapped link, so the check at click time stays
- Drag to select text past the top or bottom of the mail and it scrolls along, faster the
  further out the mouse goes. This works in the reading pane and in a mail window
- Mail tabs: middle click a mail or pick Open in new tab in its right click menu to keep it
  open in a tab above the reading pane (up to 12). Ctrl+W closes a tab, Ctrl+Tab and
  Ctrl+Shift+Tab switch, a normal click shows the mail in the open tab
- Statistics in the menu of a folder or an account opens a small window with its numbers on
  the server and on this computer (cached mails, unread, full texts, local storage, the dates
  in the cache), with a button to the Statistics page

<p align="center">
  <img src="docs/screenshots/conversations.png" width="720" alt="The columns layout with a conversation opened under its newest mail, the reply from Sent Items in between">
</p>
<p align="center">
  <img src="docs/screenshots/rules.png" width="720" alt="A new inbox rule with the From, Sent to, To or Cc and I'm in conditions">
</p>
<p align="center">
  <img src="docs/screenshots/offline-folders.png" width="720" alt="The folder menu with Available offline and Relabel, and a folder filling for offline use">
</p>
<p align="center">
  <img src="docs/screenshots/pending.png" width="720" alt="The panel of changes waiting for the server, each with Retry and Drop">
</p>
<p align="center">
  <img src="docs/screenshots/sender-card.png" width="720" alt="A mail from an unverified sender: the full domain under the name, and the sender card that says the check failed">
</p>
<p align="center">
  <img src="docs/screenshots/folder-stats.png" width="520" alt="The Statistics window of a folder: unread and subfolders on the server, the cached mails and storage on this computer">
</p>

### Search

Type words to search everywhere, or narrow it down with operators. Every term must match.
While you type, a list under the box suggests the operators that fit, and the ones in use show
as chips above the results. The x on a chip takes it out. Enter also searches the server. The
question mark next to the box has the whole list.

The scope button at the left of the box picks where to look: the current folder, the current
mailbox or all mailboxes. Ctrl+E puts the cursor in the search box. Ctrl+K (Cmd+K on a Mac)
opens the quick jump list in the middle of the window: one field, with the hits grouped in
folders, accounts, people, mails, events, settings and commands. The Ctrl K chip in the
search box opens it too. Exit search, or Esc, clears the search and takes you back.

| Operator | Finds |
|---|---|
| `from:ana` `to:bob` `cc:jan` | mails from or to someone |
| `subject:report` `body:invoice` | words in the subject or the text |
| `has:attachment` | mails with an attachment |
| `is:unread` `is:read` `is:flagged` `is:pinned` | mails in that state |
| `in:inbox` `in:"Old projects"` | mails in one folder (`folder:` works too) |
| `category:red` | mails with that category |
| `before:2026-11-30` `after:yesterday` `on:today` | mails by date (yyyy-mm-dd, `today`, `yesterday`) |
| `size:>2m` `size:<100k` `larger:5m` `smaller:500k` | mails by size |
| `"a whole phrase"` | those words in that order |
| `-word` `-from:x` | leave these out |

<p align="center">
  <img src="docs/screenshots/search.png" width="720" alt="The search box with its scope, has:attachment as a chip, the is: operators suggested and Exit search">
</p>

### Writing

- Rich text with fonts, sizes, colours, lists, alignment, headings, links and pictures
- Tables: the Table button has a grid to pick the size with the mouse, like Outlook, or
  Insert table... for a size you type. Tab goes from cell to cell, and a right click on a
  cell adds or removes rows and columns. A pasted table stays a table, and so does one in a
  draft you open again
- Emoji from the Insert ribbon: a search on the English name, a row of categories and the
  ones you used last on top. While you type, `:)` `;)` `:D` `<3` and the like turn into an
  emoji after a space. Ctrl+Z right after gives the text back, and a switch in Settings > Mail
  turns it off
- To, Cc and Bcc like Outlook: a big Send button at the left, the people as tokens that wrap
  onto more lines. Typing `;`, `,` or Enter turns the text into a token. Hover a token for
  the contact card of that person. A right click copies, removes or moves it
- When most people you write to are outside their work hours (as Microsoft 365 gives them), a bar above the To line offers
  to send it at the start of their next work hours (Schedule send) or to dismiss it
- The quick access buttons of Outlook (Save, Undo, Redo and previous or next item) sit at the
  left of the compose header, and in the title bar when the mail has a window of its own
- Request a read receipt in the Options tab, for one mail or (Settings > Mail) for every mail
- Write in a tab of the main window or in a window of its own
- Drafts are kept on the server, also for imap
- When the server can not take a draft (offline, signed out, or refused), it is kept as a
  local draft in the encrypted cache of that account. Local drafts, under "On this computer"
  at the bottom of the folder pane, lists them like a folder: a click on one puts it back in a
  mail window. When the account is online again they go to Drafts on the server by
  themselves, without copies
- Mail sent while an account is offline waits in the Local outbox, in the encrypted cache, and
  goes out when the account is online again, also after a restart. After a time-out the Sent
  Items are checked first, so a retry does not send it twice
- A mail the server refuses stays in the Local outbox. A notice says why, with Open again
  (back in a mail window) and Retry. The status bar shows "Local outbox (n)" while something waits
- The Local outbox is a folder under "On this computer", with its count (also 0). It lists every
  mail that waits and why; a click puts it back in a mail window to change or send it.
  "Local outbox (n)" in the status bar opens a panel with Open, Send now and Delete
- Send later: in 1 hour, tomorrow morning (08:00), tomorrow afternoon (13:00), Monday morning or
  a time you pick. Exchange holds the mail on the server, imap, pop3 and Gmail keep it in the
  Local outbox until its time and send it only while Kopermail is running: a mail that came due
  while it was closed goes at the next start. There a mail for later shows a clock and
  "Scheduled for ...", and Cancel send puts it back in a compose as a draft without the time
- Remind me if no reply: the bell button next to Send later (tomorrow, in 3 days, in a week or a
  time you pick). When nobody answered in that conversation by then, the bell says "No reply
  yet" and a click opens the sent mail. A reply in time drops the reminder. It is kept in the
  encrypted cache of the account and looks only at the mail Kopermail has synced
- Automatic Cc and Bcc per account in Settings > Account: they are added to every new mail,
  reply and forward of that account, visible in Cc and Bcc so you can take one out. A saved
  draft keeps what it had, read receipts and invitation answers get none
- After a send, Sent Items of that account is fetched again, so the mail is there when you look
- A forward brings the files of the original along, as attachment cards in the new mail like
  Outlook does, and the pictures in the quote of a reply or forward come along too
- The x on a mail you write always closes it. When the draft cannot be saved, you are asked
  what to do with it first
- Forward as attachment in the right click menu of a mail: the whole mail goes along as an `.eml`
  file, as it came in
- Kopermail can be the mail app for email links (Linux): pick it under Default applications in
  your desktop settings. A link opens a new mail in the Kopermail that runs already
- A reply keeps the pictures of the mail you answer. Pictures from the web come along too, but
  only when the reading pane would show them for that sender
- Click a picture in the text and a bar shows over it: a border in any colour (a row of
  colours and More colours for the rest), a shadow, a 3D frame, round corners and the size.
  Pasted pictures keep the right way up, and every click is one undo step
- Draw in a mail, like the Draw tab of Outlook: a black or red pen, a highlighter and an
  eraser on a canvas. Insert drawing puts it in the text as a picture. A draft you open
  again keeps its pictures and drawings
- Signatures per account, with a default for new mail and for replies
- Templates of three kinds: new mail, reply and forward. Each account can have a default one
  per kind (or use the one for all accounts), and a new mail, reply or forward starts with it
  filled in. The Templates menu in the mail window lists the ones of that kind and swaps the
  template part for another one, or for none. A template can bring its own signature
- "Start every reply with it" (or every new mail, or every forward) in the template editor
  makes that template the default of its kind
- Preview in the template editor shows the template filled in with the open mail, or with an
  example when no mail is open. Empty lines stay where you put them
- The AI button in the signature and template editor helps you write: say what you want, or
  pick Improve, Shorter or More formal. It knows the `{{KM_}}` variables and uses them where
  they fit, and a variable that does not exist gets a warning. Ctrl+Z takes the answer back
- Templates with variables, in the spirit of The Bat!: `{{KM_ToFName}}`, `{{KM_ODate}}`,
  `{{KM_Quotes}}`, `{{KM_Greeting}}`, `{{KM_Cursor}}`, names from your contacts, conditions
  with `{{KM_If:…}}` and more. Insert variable lists them all with a live example, and typing
  `{{` suggests them
- `{{KM_Signature:"Name"}}` puts the signature with that name in the text, and no second
  signature comes under it
- `{{KM_Cookie}}` picks a random line of Your quotes, a list you keep under Settings >
  Signatures & templates, one quote per line
- Spell check with your own words. 99 dictionaries, each with its flag, come in with one click
  from the LibreOffice dictionaries, into the folder of the app (no root needed). Search them
  by language or country
- A language per mail: the chip with the flag under the text picks the spelling language of
  that mail. Kopermail remembers it per person, so the next mail to them starts in it
- PGP: read signed and encrypted mail, sign what you send. S/MIME: see below
- Forgot the attachment? When the text says attached, enclosed, bijlage, Anhang, adjunto,
  allegato or pièce jointe and no file is there, Kopermail asks before it sends. The quoted mail
  you answer does not count
- Contact groups in Settings > Mail, one per line: a name, a colon and the people. Type the name
  in To, Cc or Bcc and pick it, then everybody of the group is added. The suggestion names the
  first people of the group
- Other From addresses for imap, pop3 and Gmail accounts (an alias of your mail box) in
  Settings > Account, Send from. A new mail picks one under its From button, and a reply starts
  from the address the mail came to. The mail server must allow the address, Gmail needs it
  under Send mail as. Microsoft accounts send from their mailbox, they have no Send from

<p align="center">
  <img src="docs/screenshots/compose-table.png" width="720" alt="A new mail with a table of three columns, one cell with a bullet list">
</p>
<p align="center">
  <img src="docs/screenshots/emoji.png" width="720" alt="The emoji picker under the Insert ribbon: a search box, the categories and the smileys">
</p>
<p align="center">
  <img src="docs/screenshots/picture.png" width="720" alt="A picture in a new mail with the picture bar: border colours, shadow, 3D, round corners and size">
</p>
<p align="center">
  <img src="docs/screenshots/compose-draw.png" width="720" alt="The Draw tab with pens, a highlighter and lines on the drawing canvas">
</p>
<p align="center">
  <img src="docs/screenshots/template-variables.png" width="720" alt="The template editor with the Insert variable list open and variables shown as coloured tokens">
</p>
<p align="center">
  <img src="docs/screenshots/template-preview.png" width="720" alt="The preview of a reply template, filled in with an example mail">
</p>
<p align="center">
  <img src="docs/screenshots/template-ai.png" width="720" alt="The template editor with the AI box open: Write it, Improve, Shorter, More formal, and a warning for a variable that does not exist">
</p>
<p align="center">
  <img src="docs/screenshots/template-result.png" width="720" alt="A reply made from a template, with the variables filled in">
</p>
<p align="center">
  <img src="docs/screenshots/dict-picker.png" width="720" alt="Add a dictionary: a search box and the list of languages with their flags">
</p>
<p align="center">
  <img src="docs/screenshots/compose-spell.png" width="720" alt="A new mail in Dutch, with the language chip and its flag under the text">
</p>
<p align="center">
  <img src="docs/screenshots/outbox-refused.png" width="720" alt="A notice for a mail the server refused, with Open again and Retry, and Outbox (1) in the status bar">
</p>
<p align="center">
  <img src="docs/screenshots/outbox.png" width="720" alt="The Outbox panel with a waiting mail, why it was not sent, Open and Delete, and the Outbox row in the folder pane">
</p>
<p align="center">
  <img src="docs/screenshots/local-drafts.png" width="720" alt="The Local drafts panel with three drafts kept on this computer, each with Open and Delete">
</p>

### S/MIME

- Sign and encrypt with an S/MIME certificate, the way Outlook, Apple Mail and Thunderbird do.
  Your certificate comes from a `.p12` or `.pfx` file, its key goes into the system keyring
- Sign or encrypt every new mail by default, or switch it per mail under Options
- While you write, each recipient gets a lock that shows whether Kopermail can encrypt to
  them. Before an encrypted mail goes out you are told who has no certificate
- Certificates of others: import a `.cer` or `.pem`, or Kopermail learns them from the signed
  mail they send you
- A signed or encrypted mail opens with a bar on top that says who signed it and whether the
  certificate is trusted

<p align="center">
  <img src="docs/screenshots/compose-smime.png" width="720" alt="A new mail with a lock per recipient: two can be encrypted to, one cannot">
</p>
<p align="center">
  <img src="docs/screenshots/smime-mail.png" width="720" alt="An encrypted and signed mail with the S/MIME bar on top">
</p>
<p align="center">
  <img src="docs/screenshots/smime-settings.png" width="720" alt="Settings, Encryption (S/MIME): your certificate and the certificates of others">
</p>

### Outlook data files (.pst)

- File > Open Outlook data file (.pst) puts the file in the folder pane as "PST: name", with
  its folders, mails and attachments. Kopermail only reads it, the file is never changed
- Copy folders of an opened `.pst` into an imap or pop3 account
- File > Export to Outlook data file (.pst) writes the folders you pick of an account to a new
  `.pst`, with attachments and the read and flag state
- Both jobs run in the background, show how far they are and can be stopped

### Export to .mbox

- Right click a folder, Export to .mbox... writes that folder to one `.mbox` file. The menu of
  every account has Export account to .mbox...: every folder becomes its own `.mbox`, in a new
  folder with the same tree as the account
- Works for Microsoft 365, Outlook.com, imap, pop3 and Gmail. The mails come from the server
  as they are (raw MIME), in the mboxrd format Thunderbird and most mail tools read
- It asks first with the number of mails and a rough size and time. The file is not
  encrypted, the question says so
- Runs in the background with a small card that shows how far it is and has Stop. Stop throws
  the half file away. A mail that fails or is bigger than 64 MB is skipped, the end says how
  many were written and skipped, and how many the server had when that differs

### Import mail and backup

- File > Import mail takes an mbox file (Thunderbird, Apple Mail, Google Takeout), a folder of
  `.eml` files, a Maildir, a Thunderbird profile or a `.zip` with one of those. Each source
  folder lands under "Imported" in the open IMAP account. Doubles (same Message-ID) and mails
  over 50 MB are skipped and counted, and Stop works at any time
- Settings > Storage > Backup writes settings and accounts (servers, rules, signatures,
  templates) to one `.kmbackup` file, without mail. Passwords go in only when you lock them
  with a passphrase. Restore shows what changes first, adds accounts and never removes one

<p align="center">
  <img src="docs/screenshots/pst-open.png" width="720" alt="An opened .pst in the folder pane, with one of its mails in the reading pane">
</p>
<p align="center">
  <img src="docs/screenshots/pst-export.png" width="720" alt="Export to an Outlook data file: the folders of the account with check boxes">
</p>

### Calendar

- Day, work week, week and month, and a split view per calendar
- A second time zone, public holidays for Belgium, the Netherlands, Luxembourg, Germany, France, the UK and the US
- Add and remove calendars, shared calendars, a filter
- The meetings of all accounts in one calendar, or of one account group (Groups in the ribbon).
  When the open account is not in the group you pick, the calendar moves to an account that is
- CalDAV calendars next to the Outlook ones, see Calendars and contacts below
- Answer invitations, a chip with your next meeting, reminders
- Drag over the half hours you want, or click one and Shift+click another. A double click, New
  event or New Teams meeting then starts with exactly that time
- Right click on an empty spot: New event or New Teams meeting, at that time
- Drag your own events to another time or day. Only start and end are changed, and Esc while
  dragging puts it back. For a repeating event you pick this event or the whole series, which
  then moves by the same time. A CalDAV series always moves as a whole for now
- The event panel has a close button, and Esc closes it too
- A date picker and time lists in the event form, in your date and time format
- The scheduling assistant in the event form: the half hours of the day, busy or free, for you
  and every attendee. Click a half hour to move the meeting there, or First free time for the
  first spot where everyone can. Work accounts only, the free and busy times come from
  Microsoft 365
- New Teams meeting from the New event menu, edit your own meetings from the panel
- Repeating events: every day, workday, week, month or year, with an end date or without
- Right click on any event: join, answer, edit, duplicate, save as .ics, cancel
- A cache in the encrypted store: the weeks you looked at open at once, also offline

<p align="center">
  <img src="docs/screenshots/calendar-menu.png" width="720" alt="The week view with the right click menu on an empty spot: New event and New Teams meeting">
</p>
<p align="center">
  <img src="docs/screenshots/dav-event.png" width="720" alt="A week with events of CalDAV calendars, one of them open in the panel">
</p>
<p align="center">
  <img src="docs/screenshots/calendar-event.png" width="720" alt="The week view with a meeting open in the event panel, its answer buttons and the close button">
</p>

### People

- All contacts in one table with A to Z letter groups, like Outlook, and columns that fit the
  room: name, email, phone, company and job title. Only the rows on screen are built, so a
  long list stays smooth (the demo has 303 contacts)
- Click a contact for the card at the right: a big picture, name and title, Send mail,
  Meeting, Edit and a star, then Contact, Organization and the recent mail of that person
- Contacts with favorites, sorting by first or last name, edit and delete
- CardDAV address books next to your Outlook contacts
- The org chart: managers, peers and reports, with title, office, phone and location. Click through or look someone up
- Hover a name in a mail for the people card, like new Outlook: photo, job title and department,
  the Teams status, out of office, contact details and the manager. Click the manager for their
  card. Work accounts only, the directory and the status come from Microsoft 365
- A coloured dot with the Teams status (available, busy, away, offline) on the people card and
  on your own picture at the top. The status is asked again every two minutes. Settings >
  General, Teams presence, switches it off, then nothing is asked at all

<p align="center">
  <img src="docs/screenshots/people.png" width="720" alt="The People page: contacts in A to Z groups and the contact card at the right">
</p>
<p align="center">
  <img src="docs/screenshots/dav-people.png" width="720" alt="People with a CardDAV address book open and a contact card">
</p>

### To Do

- Your lists with their open count, Important and Planned over all lists, Flagged email
- Add, tick off, star and delete tasks, make new lists
- Settings like the web: confirm before deleting, new tasks on top, starred on top
- A cache in the encrypted store, so the lists show at once

### OneDrive

- Home with cards of your latest files and the recent list, filtered by kind or by name and person
- My files with its folders, and the files others shared with you
- Open a file with its program, download it, or open it in the browser
- On a personal account (outlook.com) Microsoft refuses OneDrive to the session, the page says
  so instead of staying empty

### Accounts

- Microsoft 365, personal Microsoft accounts (outlook.com, hotmail.com and live.com addresses, the
  mail of outlook.live.com), Gmail, imap (with STARTTLS) and pop3 side by side, each with its own
  encrypted cache
- Shared mailboxes on the session of your Microsoft 365 account. The account list shows which
  account opens it ("via you@example.com")
- Edit on an account: your own name and colour for every account, the servers and password of an
  imap or pop3 account, the address and the owner of a shared mailbox. The account starts again
  with the new settings
- Pop3 takes the mails off the server into this computer. You choose to keep a copy on the
  server, to remove it after some days, or to remove it when you delete it here
- Your own order, names and colours
- Org Explorer, OneDrive, To Do and People belong to one account. With more accounts a button
  in the tab line of the page (on every tab, at the right) picks which one. The calendar has
  the same button in the same place
- View account opens the account page that fits: My Account for work, account.microsoft.com
  for a personal account
- Quiet hours per account: no notifications or sounds for an hour, until tomorrow, or for good
- Account groups, like Work and Home. Settings > Account makes, renames, orders and deletes them,
  and puts each account in one group or none. The folder pane shows the accounts under their group
  heading, which folds and unfolds (it remembers) and shows the unread of its accounts on hover.
  Accounts in no group come under Other accounts. Without groups the pane looks like before
- A switcher at the top of the folder pane shows all accounts or one group. With a group picked,
  All inboxes and the search in All mailboxes only cover that group. The open account always
  stays in the pane, also under a folded heading. A group without any account to show says so,
  with a link back to All accounts
- A right click on All inboxes picks what it combines: all groups or one group. The title then
  says which one, for example "All inboxes · Work"
- Per group you choose if new mail notifies, so Work can stay quiet in the evening
- Per group its own sync interval, or the same as the general one. The rows show in
  Settings > Mail under Sync by itself, only when there are groups. A group that syncs only by
  hand gets no quick inbox look either
- Ctrl+K lists "Switch to group ..." for every group. Showing all accounts, the next or previous
  group and groups 1 to 5 are in the keyboard shortcuts list, without a key until you give them one
- The status bar shows how many accounts are connected. Its arrow opens the accounts panel:
  every account with a coloured dot, its state (connected, starting, waiting for sign-in,
  stopped and why) and a button that fits, Sign in, Sign out or Cancel. A stopped account also
  gets a warning in the folder pane
- Wherever you pick an account (S/MIME, PGP, CalDAV, search folders and more) it is the same
  button with the colour dot and the name. Its list scrolls, and with many accounts it gets a
  search field
- While an account waits for its Microsoft sign-in, a bar under the top bar names it, with a
  Sign in button. Other accounts that wait show as chips on that bar, each with its own Sign
  in, and "and N more" after a few. The sign-in window names the account as well, in its
  title and in a small bar on top, so with more accounts you know which one to sign in

On a personal Microsoft account (outlook.com) the mail api of the session reads fine, but the
server refuses every change made through it. So the changes of such an account (read, flag,
move, delete, saving a draft and sending) now go the way the Outlook web app goes itself. This
route is new and not yet confirmed on a live account. Each call writes its shape to the log
(field names, no content), and when one fails the whole answer of the server goes there too.

<p align="center">
  <img src="docs/screenshots/accounts.png" width="720" alt="The accounts panel of the status bar: every account with its state and a Sign in, Sign out or Cancel button">
</p>
<p align="center">
  <img src="docs/screenshots/account-edit.png" width="720" alt="Editing a shared mailbox: name, colour, mailbox address and the account it is opened through">
</p>
<p align="center">
  <img src="docs/screenshots/sign-in.png" width="720" alt="Dark theme: the sign-in bar with the other waiting accounts as chips, and the accounts panel open below">
</p>

#### Gmail

Gmail works in two ways. With an app password it is a normal imap account: make an app password
on the security page of your Google account (two-step verification has to be on) and use it in
place of your password.

Sign in with Google needs no password in Kopermail, but it does need an OAuth client of your own:

1. In the Google Cloud console, make a project and enable the Gmail API.
2. Fill in the OAuth consent screen and add yourself as a test user.
3. Credentials > Create credentials > OAuth client ID, of the kind Desktop app.
4. Paste its client id and secret in Settings > Account, Google sign-in. The secret goes into
   the system keyring.

The only scope asked is `https://mail.google.com/` (imap and smtp). Your default browser opens for
the sign-in, and Kopermail keeps the sign-in in the keyring.

<p align="center">
  <img src="docs/screenshots/gmail.png" width="720" alt="Adding a Gmail account, with Sign in with Google and the app password field">
</p>
<p align="center">
  <img src="docs/screenshots/pop.png" width="720" alt="Adding a pop3 account: address, name and the servers">
</p>

#### Calendars and contacts (CalDAV and CardDAV)

Calendars and address books of Nextcloud, Radicale, Baikal, SOGo, iCloud, Fastmail and other
servers show next to the Outlook ones in Calendar and People. Add one in Settings > Calendar,
Calendars & contacts: give the server address, or only your mail address and Kopermail finds
the server. Then pick the calendars and address books to show. An imap or pop3 account can lend
its login. They sync at the start, every few minutes and when you ask, and a copy stays in the
encrypted cache.

### Statistics

- A page of its own in the left bar (Ctrl+7): mails, unread, folders and space over all accounts,
  and per account
- On top, what every account takes on this computer: one bar per account with the cache, the
  full texts and the offline files, biggest first, and the total
- Donut charts of mail per account, read and unread, and what is kept offline, the folders of each
  account, the biggest folders
- From the local cache: mail per day, mail per hour of the day, the top senders, attachments
- The size of each mailbox on the server, and the limit when the server gives one (imap quota).
  The total says which accounts gave no size
- Print it, save it as PDF, or switch the page off in the settings
- Statistics in the right click menu of a folder or an account opens a small window with the
  numbers of only that folder or account

### Storage

Settings has a Storage group with four pages. Mailbox on the server shows how full the mailbox
is, like in Outlook: the used space against the limit, a bar split per folder, and a table with
the size and number of mails of every folder. The table sorts on each column, has a filter and
shows 25 folders a page. Pick another account at the top. Empty clears a folder on the server
(only for the account that is open in the folder pane). When the server gives a limit,
"Your mailbox is n% full" shows under the folders as well.

<p align="center">
  <img src="docs/screenshots/mailbox-storage.png" width="720" alt="Settings, Mailbox on the server: 1.8 GB used of 2.0 GB, a bar per folder and a sortable table with size, message count and an Empty button per folder">
</p>

Disk usage shows the same bars per account and
where the cache of the open account lives. Kept offline lists the folders and whole accounts
that stay readable without a connection. Clean up has the keep period, the cleanup after a sync
and a button to clean up now.

<p align="center">
  <img src="docs/screenshots/storage.png" width="720" alt="Settings, Disk usage: a bar per account with full texts, offline files and the mail list, and the cache of the open account">
</p>

### Notifications

- Desktop notifications with sound, and a notifications panel with a filter
- New mail that comes in shortly after the last notification updates that one, so they do not
  pile up. Popups go away after a time you choose
- On Linux the notification of one new mail has Archive, Mark as read and Delete, and a click opens
  the mail. For more mails at once there is only Mark as read. While Kopermail is locked there are
  no buttons
- The unread count on the icon in the task bar or dock (Linux: KDE Plasma, the Ubuntu dock and
  others that know this signal). Settings > Notifications turns it off
- A meeting reminder shows as a card under the tab row, with Snooze, and Join when the
  meeting has a link. The bell at the top right keeps the new mail and reminders of this session
- When someone reacts to a mail you sent (work account, mail of the last two weeks) you get a
  notification and a bell entry, like "Ann reacted 👍 to your message"
- A tray icon, start minimised
- Start Kopermail when you sign in (Settings > General): an autostart entry on Linux (also in
  the Flatpak), the Run key on Windows, a LaunchAgent on macOS
- A proxy of your own (Settings > General): the system proxy (default), no proxy, or a manual
  http://, https:// or socks5:// address. Used for the web requests of the app and the sign-in
  browser. Imap and pop3 go over a socks5 proxy too, smtp connects directly

### Keyboard shortcuts

- Settings > Keyboard shortcuts lists every command in groups, with a search
- Change a key by pressing the new one. Reset puts one back, Reset all puts them all back
- A key that another command has already gives a warning, and you can take it over
- The Help page (F1) shows every command with the keys it has now

<p align="center">
  <img src="docs/screenshots/shortcuts.png" width="720" alt="Settings, Keyboard shortcuts: commands with their keys and a Change button">
</p>

### Look and feel

- The top bar is the title bar, with its own minimise, maximise and close buttons. Prefer the
  bar of your desktop? One switch in Appearance brings it back
- Colour schemes in light, dark or following the system, the font size, a compact list
- A big or small ribbon, the folder pane on or off, the reading pane right, below or off
- Your own app name, 24 or 12 hour time, month names or numbers in dates, the first day of the week
- Settings in a popup with a search box. The pages use the full width up to a readable line
- The sizes you give the panes (the folders, the message list, the AI panel, the calendar side
  and the event panel) come back after a restart
- The latest status message in the status bar, the arrow next to it opens the ones before
- The app grid in the top bar opens Word, Excel, PowerPoint and Teams in the browser
- Emoji in colour or in black and white, for the whole app (picker, compose and reader). When
  the font for that style is not installed, the other style is used, and Appearance says so.
  A skin tone for hands and people put in from the emoji picker. On Linux, Install next to the
  black and white style fetches its font (Noto Emoji) into your own font folder, no root needed
- Add-ons in Settings > Add-ons. For now these are themes: a theme gives its own colours to
  the top bar, the side bar, the ribbon, the folders, the message list and the reader, and can
  put a picture behind any of them. The From Kopermail tab is the gallery, Install puts a theme
  on your computer and Use turns it on. Nine themes so far: Aurora Fjord, Harbour Night, Linen
  Morning, Desert Dusk, Sakura Mist, Deep Ocean, Alpine Morning, Midnight Forest and Kitten
  Blush. Or add your own theme file with Add theme file. Installed themes live in the
  `addons/themes` folder of the Kopermail settings. A theme holds no code. Kopermail refuses
  colours that are hard to read, redraws every picture as a new PNG and keeps a layer over it
  so the text stays readable. While a theme is on, Theme and Color scheme in Appearance are
  greyed out. How to make one: [themes/README.md](themes/README.md)

<p align="center">
  <img src="docs/screenshots/addons.png" width="720" alt="Settings, Add-ons, the From Kopermail tab: the theme gallery with a preview, a description and an Install button per theme">
</p>

### AI

- Hands the open mail to a command-line tool you set up: summarise, draft a reply, list action
  points, translate, or ask your own question
- The AI menu on an open mail starts a task at once: Summarize, Draft a reply, Action points,
  or a translation into one of your languages. The panel opens with the answer
- The AI button in the status bar opens the panel or makes it small, on every page. Its dot
  turns orange while busy, green with an answer and red on an error
- Translate into the languages you pick in the settings, up to five, each with its flag, or
  any other of almost fifty through a search
- In the calendar it takes the open event: summarise the meeting, prepare an agenda, or write
  to the organiser
- In a new mail it rewrites the text you select, or improves the layout, and Ctrl+Z takes it
  back. Pictures and the quoted mail stay as they are
- The panel sits next to the mail, under it, or floats. The floating card moves when you drag
  its header, and a double click on the header puts it back at the bottom right
- One switch in the settings turns it off completely

<p align="center">
  <img src="docs/screenshots/ai-menu.png" width="720" alt="The AI menu on an open mail: Summarize, Draft a reply, Action points and translations">
</p>
<p align="center">
  <img src="docs/screenshots/side-panel.png" width="720" alt="The AI panel floating over an open mail, with a summary">
</p>

### MCP

- A local MCP server on 127.0.0.1, port of your choice
- Named tokens you can revoke, and per account the folders a tool may read
- A tool can propose a draft, Kopermail never sends one by itself
- Mail comes in pages of at most 200, with `has_more` and `next_offset` to read on

### Gateway

Kopermail signs in to Microsoft 365 through a real browser. Many organisations only accept
that sign-in from certain places: a managed or compliant device, one operating system
(Windows), the company network or a known IP range (named locations), or a device with its
own sign-in token, like an Entra-joined Windows PC with single sign-on. Your own Linux or Mac
PC is then refused, or asked for MFA again and again.

`kopermail-gateway` fixes that by running the browser on a machine that is allowed: a company
Windows PC, or a VM on the company network. Kopermail stays on your own desktop and drives
that browser from a distance, over TLS 1.3 with a pinned certificate plus a user and password.

<p align="center">
  <img src="assets/diagrams/gateway.svg" width="900" alt="Kopermail on your PC connects over TLS 1.3 with a pinned certificate, a user and a password to kopermail-gateway on an allowed machine. The gateway runs the browser with the company session, and that browser talks to Microsoft 365.">
</p>

It helps in a few more ways:

- The session browser and its processes run on the gateway machine, not on your PC. The
  render browser that draws your mails still runs locally.
- One allowed machine can serve several Kopermail users. Each user gets a browser profile of
  their own, and each account of that user its own profile under it.
- The browser profile with the company session stays on the gateway machine. It never lands
  on your personal PC. Kopermail itself still keeps its tokens in memory and your mail in
  its encrypted cache, as it always does.

The gateway does not get around a security policy. It uses a device your organisation
already trusts, so follow the rules of your company and ask IT when in doubt.
Gmail, imap and pop3 accounts do not use the gateway at all.

Mail data does pass through the gateway on its way back to Kopermail, because the session
browser is the one that makes the requests to Microsoft. The gateway checks every devtools command
Kopermail sends, and passes the answers of the browser back as they are, without reading
them. It does not store or log mail content. Its log holds things like connections, sign-ins,
browser starts and blocked commands.

On the VM (Windows, Linux or macOS), first give the download a fixed place and its plain
name, for example `C:\Tools\kopermail-gateway.exe` or `~/bin/kopermail-gateway`. Autostart
remembers that path, so after a move you run `autostart install` again.

```sh
kopermail-gateway init --listen 192.168.122.10:9443   # settings + certificate, shows the fingerprint
kopermail-gateway user add bart                        # password asked twice, only a hash is kept
kopermail-gateway                                      # runs it with a tray icon
kopermail-gateway autostart install                    # optional: start at login
```

Or let it ask: on Windows the first start opens a setup window (later again under Set up…
in the tray). It walks through who may connect (only this machine, or the network with an
explicit opt in), the port, the user and password, and checks the browser. At the end it
shows the exact values for Kopermail with a copy button. In a terminal on any system,
`kopermail-gateway setup` asks the same questions. Both write the same files as `init` and
`user add`.

Then in Kopermail, under Settings > Gateways, fill in the address, the fingerprint, the user
and the password. Press Test connection, and switch on the accounts that need it. You can have
up to five gateways, each with a name, for example one per customer. One is the default for
new accounts, and every account picks its own. Two gateways can not share the same address
and port. The password sits in the system keyring, and when you change the address or the
fingerprint of a gateway Kopermail asks for it again. The
address and the fingerprint are also in `connection.txt` in the data folder (tray: Show
connection details).

Name of this computer, on the same page, is what the gateway shows next to the account, for
example "RackSpace on Bart-laptop", so on the gateway you see who is connected. Left empty it
is the name of the computer. An older gateway does not know the name yet, and Kopermail then
connects without it. When an account waits for a sign-in on a gateway, the account list says
"check gateway" with the name of that gateway.

The Connections part of that page shows what goes through the gateway while the page is
open: the open connections (the name Kopermail sent, or a pseudonym of the account, address, since when, bytes and the rate
now), a throughput graph for the last 10 minutes, 24 hours or 30 days, and totals. On the
Windows machine itself, Statistics… in the tray shows the same in a window. Only byte counts
are kept, never content. The daily totals are saved in `traffic.json` so 30 days survive a
restart. Kopermail reads the numbers after the normal sign-in, with the same password and
lockout.

<p align="center">
  <img src="docs/screenshots/gateway-stats.png" width="720" alt="Settings, Gateway: the open connections, the throughput graph of the last 10 minutes and the totals">
</p>

When you add an account, the add buttons and the welcome popup have a switch "Run new
Microsoft accounts through the gateway", or a Set up a gateway button when there is none yet.
On Windows the firewall blocks the port at first. `init` prints the `New-NetFirewallRule`
command that opens it. Run it once in an admin PowerShell. SmartScreen may also warn the
first time you start the `.exe`, because it is not signed. Autostart begins at login, not
at boot, so a VM that runs unattended needs automatic logon for that user. When an account
has to sign in again, its sign-in window opens on the VM and you sign in there.

A gateway user gets full control of a browser on the VM, running as the account the gateway
runs under. Treat that password like the password of that account, and give the gateway its
own Windows account without admin rights. The connection is TLS 1.3 with a pinned
certificate, plus a user and password (Argon2id). After 5 different wrong passwords for one
user from one address, that user waits 15 minutes there. The gateway also checks every
devtools command Kopermail sends. Only the ones the session uses get through, navigation
only to Outlook and Microsoft sign-in pages, and downloads stay off. A `file://` page of the
VM or any other site gets an error back.

The browser on the VM starts with extensions off. A company sign-in through Chrome can need
the Microsoft SSO extension for the device check. In that case switch off "Browser extensions
off" in the tray menu (or set `disable_extensions = false` in `gateway.toml`). Edge does that
check without an extension.

- Tray icon: grey when idle, in colour with active connections, a red dot on an error or
  when no browser is found. The menu lists every connection with its own Disconnect, shows
  the last problem, and you pick the browser (Edge, Chrome, Chromium) there
- The same small app window as Kopermail uses, hidden when no sign-in is needed. On
  request the sign-in window starts minimized
- `autostart install` uses the Run key, XDG autostart or a LaunchAgent, per user and
  without admin rights. It is not a system service, because the sign-in window needs your
  desktop
- Settings are in `gateway.toml`, `kopermail-gateway help` lists every command
- The log is `logs/gateway.log`. It rolls over at 5 MB while the gateway runs, and 5 files
  are kept (`gateway.log` and `gateway.log.1` to `.4`), so never more than 25 MB

#### On an Android phone

The gateway also runs as an app on an Android phone (Android 11 or newer). That helps when
your company accepts your phone, for example through Intune, but not your laptop. The app has
the same gateway inside. Instead of Edge or Chrome it uses the WebView of the phone, one per
account, each in its own process with its own cookies. Kopermail connects to it like to any
other gateway.

1. Download `kopermail-gateway-<version>-android.apk` from the release (it is not in the Play
   Store) and open it on the phone. Android asks once whether the browser may install apps. A
   newer apk installs over the old one, users and sessions stay.
2. Under Users, tap Add user or set password and make a user for yourself.
3. Under Gateway, tap Start gateway. It listens on `0.0.0.0:9443` unless you change that
   first under Listen on. The screen then shows the address on the Wi-Fi network and the
   certificate fingerprint, with Copy address and Copy certificate.
4. In Kopermail, add it under Settings > Gateways like any other gateway: address,
   fingerprint, user and password.

When Microsoft wants a sign-in, the phone shows a notification "Microsoft wants a sign-in".
Tap it and sign in on the phone. After that the session works without the page being open.
After 90 seconds without use the session parks on a blank page, so Outlook does not keep
running and loading mail in the background.

Sessions lists the accounts that use the phone, at most five, by the name Kopermail sends
(account and computer, see Name of this computer above). Each one shows whether
Kopermail is connected, from which address, and the bytes in and out. Open page shows the
sign-in page of that session when Microsoft asks for one. Your mail never shows on the phone:
once the session is on Outlook, the page shows a short note instead, and a sign-in page closes
by itself as soon as Outlook loads. Disconnect closes the session at once and keeps that
account out until you tap Allow again. A passkey does not work in the app: Android only gives
one to an app the site trusts, and Microsoft's sign-in page does not trust this one. When the
page asks for a passkey, the app says so. Pick "Sign in another way" there (Authenticator, a
code or a password). An account that only allows a passkey gets "requires additional sign in
methods" without any choice: that account needs a gateway on a computer. While the gateway runs, its notification shows how many sessions
are connected and who they are. On the lock screen it only says that the gateway runs.

The switch "Ask fingerprint or PIN" asks the screen lock of the phone before the gateway
starts, before a session page opens and before users or sessions change. Disconnect never
asks, so you can always cut access off with one tap. The session page can not be
screenshotted, and the app data is left out of backups and of a move to a new phone.

Pause traffic stops all traffic for a while without stopping the gateway, Kopermail stays
connected and goes on after Resume traffic. The switch "Pause traffic on mobile data" does that
by itself when the phone leaves Wi-Fi, and goes on when it is back. The switch "Start the
gateway when the phone restarts" (off by default) starts it after a reboot. With the fingerprint
lock on nobody is there to unlock it, so then a notification asks you to tap and start it.

Leave USB debugging off. With it on, anyone with the phone unlocked and a cable can read the
Microsoft session, and the app shows a red warning for that. The phone has to stay on the same
network as Kopermail. Android may still slow the app down in deep sleep, so a phone that is
also the gateway is best left on its charger.

Build the app yourself with `android/gateway/build.sh`. It needs the Android SDK, the NDK and
`cargo-ndk`, and no gradle. Set `ANDROID_SDK_ROOT`. For a release, also set
`KOPERMAIL_KEYSTORE` and `KOPERMAIL_KS_PASS`. Without them it signs with the debug key, which
is only for testing.

### Terminal

`kopermail-tui` is Kopermail in a terminal, for SSH, a small screen or people who like the
keyboard. It uses the accounts, the mail cache and the gateways of the window app, so there is
nothing to set up twice.

- Folders, the mail list and the open mail in three panes. `F` folds the folders to a strip.
  HTML mail shows as text with clickable links, `O` opens it in the browser.
- Reply, reply all, forward and new mail in a form with name completion. `ctrl+e` writes the
  text in `$EDITOR`. Drafts go on with `e`.
- Delete, archive, move, junk, block sender, read and unread, flags, undo, and all of that on
  more marked mails at once. Search in the local cache with `/`.
- Attachments to save or open, the address book with photo and Teams presence (kitty, sixel or
  iTerm2 pictures, else coloured blocks), new folders, rename and delete.
- Calendar (`K`, week, day and list, answer invitations), contacts (`P`) and To Do (`T`).
- The assistant (`i`): summary, draft reply, actions, translate or a question, with the agent
  picked in the window app.
- The mouse is on (`m` toggles it), the keys at the bottom can be clicked, `?` shows them all.

A Microsoft account signs in once in the window app or with Open page on its gateway. When
the window app runs, the terminal version borrows its session over a local socket, so both can
run together. When the app closes, it starts a session of its own. An account with a gateway
always goes through that gateway.

```sh
kopermail-tui --demo        # made-up mail, nothing on disk
kopermail-tui --account 2   # start in the second account
kopermail-tui --gateways    # pick, add or test a gateway, give it accounts
```

## Privacy and security

- Tokens stay in memory. They are taken from the browser session and never written to disk.
  The Google sign-in, imap and pop3 passwords and S/MIME keys go into the system keyring.
- The mail cache is a SQLCipher database. Its key lives in the system keyring (Secret Service,
  Keychain or Credential Manager). When the keyring holds the key but is locked at start,
  Kopermail stops and asks you to unlock it, so it never makes a second key that can not open
  your cache.
- A PGP signature only shows as good when the key that made it was not revoked and not
  expired when the mail was signed, and a subkey also needs the sign flag.
- Pictures in mail are unpacked with a limit (16,384 pixels per side, 256 MB), so a tiny
  file that claims to be a huge picture can not eat your memory.
- An optional PIN of 6 to 10 digits locks the window and the mail windows, by hand, at start or
  after some idle minutes. Next to the PIN you can unlock with a pattern on 9 dots. While locked,
  notifications show no sender or subject. PIN and pattern are kept as Argon2 hashes, and the lock
  settings have a copy in the keyring: taking the PIN out of the settings file does not unlock
  the app. They guard the screen, the files are guarded by the cache key.

  <img src="docs/screenshots/lock.png" width="380" alt="The lock screen with the PIN field">
- Mail is rendered with scripts off and remote content blocked until you allow it per sender.
- Settings > Privacy & security. Block trackers takes the spy pixels out of a mail before it is
  drawn, also after Show pictures, and the mail says how many it blocked. Clean links takes
  utm_source, fbclid, gclid and the like out of a link before your browser opens it. Both are
  off until you switch them on. It is a guess on the mail itself: tiny or hidden pictures and
  known tracking services. A tracker in a background of the mail still loads when you show the
  pictures
- Phishing warnings, on from the start: a link whose text says one site but goes to another
  asks first, and mail from a domain that only looks like yours or a known brand (rnicrosoft.com,
  paypa1.com, punycode) gets a red bar. An External sender bar on mail from outside your
  organisation can be switched on, for work accounts with their own domain

  <img src="docs/screenshots/privacy.png" width="720" alt="Settings, Privacy & security: Block trackers, Clean links and the three phishing warnings">

  <img src="docs/screenshots/phishing.png" width="720" alt="The question before a link that says example.com but opens billing-portal.example.net, over a mail from exarnple.com with the Look-alike sender bar">
- The logs mask addresses and tokens, and never hold mail text. When outlook.com refuses a
  change, the normal log only gets the error code of the server, not its answer.
- `cargo audit` is clean, apart from three advisories in crypto crates that the `pgp` crate
  pins and that can not be updated yet. They are listed with their reason in
  `.cargo/audit.toml`. They do not reach Kopermail: one needs a nightly compiler, the other
  two need an attacker who can time many decryptions, and Kopermail only decrypts locally.
- Kopermail talks to the browser over a pipe, not a network port, so no other program can attach.
  It only shows the browser when Microsoft asks you to sign in, as a bare window with the
  sign-in page and nothing else.
- The browser it drives never saves a download. Kopermail fetches attachments itself.
- It works behind Microsoft Defender for Cloud Apps, through the same proxied hosts the browser uses.

## Install

Every release on the [Releases page](https://github.com/bschelst/kopermail/releases) has:

| Platform | Files |
|---|---|
| Linux | `.AppImage`, `.deb`, `.rpm`, Arch `.pkg.tar.zst`, `.flatpak`, plain `.tar.gz` |
| Windows | `-setup.zip` for x64 and ARM64, with the `-setup.exe` in it: one click, it installs for your own account without admin rights, adds Start menu and desktop shortcuts and opens Kopermail. Uninstall it under Settings > Apps, your mail and settings stay. Installed like this it updates itself: once a day it looks on GitHub, downloads a new version and puts it in when you close Kopermail (off under Settings > About). Or the `.zip` with `kopermail.exe` (unzip it, then start the exe) |
| macOS | `.zip` with `Kopermail.app`, for a Mac with Apple Silicon (M1 or newer) and macOS 14 Sonoma or newer. Intel Macs are not supported |
| Gateway | `kopermail-gateway-<version>-<os>`: `.tar.gz` for Linux and macOS, for Windows a one-click `-setup.exe` in a `-setup.zip` (no admin rights, it opens the setup of the gateway right after, and it updates itself at the next start, off with `updates = false` in the config) or a `.zip` with the `.exe`, both for x64 and ARM64, `.apk` for Android 11 and newer |
| Terminal | `kopermail-tui-<version>-<os>`: `.tar.gz` for Linux and macOS, `.zip` with the `.exe` for Windows x64 |

The macOS app is not signed with an Apple Developer ID and not notarized yet, so macOS
blocks it the first time with "Kopermail cannot be opened". Unzip it, move `Kopermail.app` to
Applications and try to open it once. Then go to System Settings > Privacy & Security and
click Open Anyway next to the line about Kopermail. Or remove the download mark in a terminal:

```sh
xattr -dr com.apple.quarantine /Applications/Kopermail.app
```

After that it opens like any other app.

For the Microsoft session you also need Microsoft Edge, Google Chrome or Chromium. A
Firefox-based browser does not work there. An imap, pop3 or Gmail-only setup needs no
Chromium-based browser at all.

A browser installed as a Flatpak is found too: Edge, Chrome, Chromium, ungoogled-chromium,
Brave, Vivaldi and Opera. A Snap browser is not supported, its confinement does not accept the
hidden profile Kopermail gives it.

The browser for the session runs hidden and starts with fewer processes than a normal one.
When the session is quiet for a while, the Outlook tab parks on a small static page, so it does
not hold the whole web app in memory. It wakes up again before the next request.

Mails are drawn by a separate render browser. Nothing starts it when Kopermail starts: the
first mail you open does, and the one for remote pictures only starts after Show pictures.
When no mail was opened for 5 minutes it closes again, which gives back some 450 MB with its
helpers. On X11 the frame timer stops when nothing on screen changes, like it does on
Wayland, so an idle window stops drawing frames.

## Build from source

You need a recent stable Rust toolchain. On Debian or Ubuntu, install the headers first:

```sh
sudo apt install pkg-config libfontconfig-dev libfreetype-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-dev libxcb1-dev
```

Then:

```sh
cargo build -p app --release
./target/release/kopermail
```

On Windows a plain `cargo build -p app` does not compile: the Windows part of gpui needs the
patches in `scripts/gpui-windows-patches`. In Git Bash (with `jq`) run
`scripts/build-windows.sh`, it applies them to a copy and builds `target/release/kopermail.exe`.
Other cargo commands go the same way, for example `scripts/build-windows.sh test`.

The terminal version is `cargo build -p tui --release`, it gives `target/release/kopermail-tui`.
`scripts/build-freebsd.sh` cross builds it for FreeBSD from Linux.

`kopermail --demo` starts with a made-up mailbox and no sign-in. It is handy for a first look
and for screenshots, and it never touches your real cache. `--demo-open=columns`,
`--demo-open=stats` and the others in `crates/app/src/main.rs` open a given screen right away.

The terminal only gets warnings and errors. Everything else goes to the log file. Set `RUST_LOG`
to see it all on the terminal as well.

Linux packages are built with `packaging/linux/package.sh` (see the comments at the top of that
script). The macOS bundle comes from `scripts/build-macos.sh`.

## What is not there (yet)

- Groups: the APIs we can reach from the session do not cover them.
- Changes in the In-Place Archive: it can be read, not changed.
- Signatures stored in Outlook: Microsoft has no public API for them, so we keep signatures local.
- Copying a `.pst` into a Microsoft 365 or Outlook.com account: for now it goes into an imap or
  pop3 account only.
- Changes on a personal Microsoft account (outlook.com) go through a new route that still has to
  prove itself on a live account, see Accounts above.
- Setting an Outlook reaction yourself: Microsoft has no public API for it, so reactions are
  read only.
- Browsers installed as a Snap.
- The Windows and macOS builds are new. We test them less than the Linux one, so tell us what breaks.

## License

Kopermail is free software under the [GNU General Public License v3.0](LICENSE).

The `.pst` reader and writer in `crates/pst` stays under the MIT license, see [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES). The flags are from the flag-icons
project, also MIT, see [assets/flags/LICENSE](assets/flags/LICENSE).
