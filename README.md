# Ferro Browser

A fast Windows browser written in **Rust + Tauri 2**, built for intranet work.

| You asked for | How Ferro does it |
|---|---|
| Large & frequent intranet pages load super fast | Your ⚡ favourites and most-used intranet pages are **pre-loaded in hidden tabs** and refreshed in the background. **Slow pages (≥ 3 s) are chosen first.** Opening one, from a favourite, the address bar or **a link inside another page**, just shows the already-rendered copy. Links are **prefetched on hover** (pre-rendered on intranet hosts), except on huge pages, where that would cost more than it saves. A 1 GB disk cache, QUIC and GPU rasterisation are on. |
| Built-in complete page indexing, including links one layer down | Every page you open is indexed (full text, tantivy). **🔍 / Ctrl+K opens *Index & search* for the current tab.** **Index linked pages** fetches that page's links one level down, including linked **PDF, Word, Excel and CSV** files. The fetching happens inside the page, so your cookies and Windows sign-in apply. Links are fetched one at a time, and it stops if the server gets slow. Each press indexes the next batch. Search **This tab** (the page plus its linked pages) or **All pages**. Clicking a match in the current page jumps to it. Nothing leaves your PC. |
| Quick shortcuts to favourite pages | Favourites bar, **Alt+1…Alt+9**, **keywords** typed in the address bar (e.g. `hr`), a speed dial on the new-tab page, and **Ctrl+D** to add the current page. Favourites can also be folders or programs. |
| Auto-login pages | Saved logins are filled in (and optionally submitted) when the page loads. Passwords are stored encrypted in Ferro's own vault (`vault.bin`), so they travel with a portable copy. Ferro offers to save a login when you sign in. Plain-http intranet sites such as `http://vma` count as intranet automatically (single-word host names, private IPs, .local/.corp/…). Sites that use **Windows sign-in (NTLM/Kerberos)** log in silently once their hosts are listed under *Settings → Windows single sign-on hosts*. |
| Built-in PDF, Word ("dic") and Excel viewer | Every attachment / file link gets small **View · Save · Open** buttons. **View** shows it inside Ferro. **Save** puts it in Downloads. **Open** opens it in Excel / Word etc. PDFs use Edge's built-in viewer, and Ferro shows them inline even when the server forces a download. `.docx` and `.xlsx/.xlsm/.xlsb/.xls/.ods/.csv` are rendered by Rust (no Office needed). `.doc/.ppt/.pptx/.rtf` are converted to PDF if LibreOffice is installed. Each preview has **Open in desktop app** and **Show in folder** buttons. |
| Search like the VMA Search bookmarklet | Your **VMA Search v10.5** bar is built in and appears by itself on VMA pages (hosts listed under *Settings → VMA Search*). **🔍 / Ctrl+K** opens it on any intranet list page; pages without a list get Ferro's own index search (Shift+click 🔍 always does). |
| Split view | **Split button / Ctrl+\\** opens the current page again on the right. Each half has its own ◀ ▶ ⟳ bar; click a half to make it active (the address bar follows it). Picking another tab shows it in the active half. ⇄ swaps sides, × leaves split view (both tabs stay open). |
| Clipboard with pins and shortcut words | **📋 / Ctrl+Shift+V**: everything you copy in Ferro (and texts from your phone) is kept; pin what you reuse. **Shortcut words**: type e.g. `ackm` + Space/Tab in any text box on an intranet page and it becomes your full text (a complete mail, a signature…). Works inside VMA mail editor frames too. |
| LocalSend to and from the phone | Ferro is always visible in the **LocalSend** app on your phone, no internet needed: it announces itself every 2 s and searches the Wi-Fi / hotspot network for phones every 20 s (like LocalSend's own fallback, so it works even where multicast is blocked). **Wi-Fi only** (default): Ferro uses only the Wi-Fi adapter and the PC hotspot, never the wired ship / office LAN. If Wi-Fi isn't connected to a network, Ferro **starts the Windows hotspot** by itself; 📋 → *Phone* shows its name, password and a QR code for the iPhone camera. **Text** pops up with *Paste into page* and goes on the clipboard (optionally typed straight into the box you're in). **Photos/files** get *Attach to page*, which fills the page's upload box (they're also saved in `Downloads\LocalSend`). **Bookmarklets** (`javascript:` text) get *Run on this page* / *Save to favourites*; bookmarklet favourites run on the page you're looking at. 📋 → *Phone* also sends text or the page link to the phone. The first time, allow Ferro in the Windows Firewall prompt. |
| Portable (pen drive) | When `ferro-browser.exe` is not under Program Files, Ferro keeps **everything** (settings, favourites, passwords, clipboard, index, saved copies, browser cookies) in a **`FerroData`** folder next to the exe. Copy the exe together with `FerroData` and carry on on any PC. |
| Download all (like DownThemAll!) | **⬇ / Ctrl+Shift+D** lists every link, attachment and picture on the page (frames too). Tick types (Documents, Spreadsheets, Pictures, Archives…) or use the fast filter (`*.pdf, *report*` or `/regex/`). **🔎 Look inside linked pages** adds the attachments of every page linked from this one (one level down). Choose folder, sub-folder and a renaming mask (`*name*`, `*ext*`, `*text*`, `*title*`, `*num*`, `*date*`, `*host*`, `*subdirs*`), what to do if a file exists, and how many at once. The queue shows progress and speed, with pause / resume (continues where it stopped), retry and cancel. Downloads use your browser sign-in. |
| ScrapBook (like ScrapBook X) | **📚 / Ctrl+Shift+S** saves the page for good, offline: pictures and styles are saved with it, scripts left out, form values and charts kept. Save the whole page or only the selection, and optionally the pages it links to (1–3 levels, same site), with their links pointing to each other. Folders, notes, and search through titles, notes and the text of every saved page. Saved pages open with a toolbar: highlighter (4 colours), sticky notes, remove parts, undo, save. |
| Offline AI for mails (Ollama) | **✨ / Ctrl+Shift+E** in the mail you're writing: Improve mail, Fix spelling & grammar, More formal, Shorter, Friendlier, Write a reply, Summarise, Translate, or your own instruction. The answer streams in; **Replace in page** puts it back in the mail (Ctrl+Z undoes). There is also a free chat. **Link Ollama folder…** once (e.g. your *Offline Chatgpt AI* folder): Ferro finds `ollama.exe` (or `RUN-PORTABLE.bat`) and the models and starts Ollama itself, hidden, whenever Ferro starts. Nothing leaves the PC. |
| Open folders in Explorer & launch .exe from the browser | Type `\\server\share`, `C:\Tools` or `C:\Tools\app.exe` in the address bar. Click `file://` / `\\server` links on intranet pages, or add folders and programs as favourites (with arguments). Pages on **trusted hosts** open folders directly. Programs ask first unless you allow-list them or switch the policy. |

## Get an .exe without installing anything (GitHub)

Upload this folder to a GitHub repository, then open **Actions → Build Windows → Run workflow**. After roughly 10–15 minutes, download **Ferro-Browser-Windows** from the run page. It contains:
* `ferro-browser.exe`: portable, double-click to run
* `…_setup.exe`: installer

## Build on your own PC (Windows 11)

1. Open **Terminal (Admin)** and run:
   ```powershell
   winget install --id Microsoft.VisualStudio.BuildTools -e --override "--passive --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
   winget install --id Rustlang.Rustup -e
   ```
   Close the terminal, open a new one, then run `rustup default stable-msvc`.
   WebView2 is already part of Windows 11.
2. Install the Tauri CLI:
   ```powershell
   cargo install tauri-cli --version "^2" --locked
   ```
3. Run it, or build an installer:
   ```powershell
   cd ferro-browser\src-tauri
   cargo tauri dev        # run in development
   cargo tauri build      # installer in src-tauri\target\release\bundle\ (NSIS .exe and .msi)
   ```

There is no npm / Node step. The UI is plain HTML/JS in `ui/`.

> This project was written without being compiled: the machine it was produced on could not download crates. Expect a few small compiler fixes on the first `cargo tauri dev`. Each error points to the exact line. The code targets Tauri ≥ 2.8, tantivy 0.22, calamine 0.26, quick-xml 0.36 and keyring 3.

## First things to set (⚙ → Settings)

* **Trusted intranet hosts**: e.g. `*.corp.local`, `intranet`, `10.20.*`. Pages on these hosts are pre-rendered on hover and can be pre-loaded. They can also open folders without a prompt.
* **Windows single sign-on hosts**: same format. This gives silent NTLM/Kerberos login. Restart Ferro after changing it.
* **Pages kept pre-loaded**: default 3. Each costs about 50–150 MB of RAM. Mark favourites with ⚡ to pin them.

## Keyboard

`Ctrl+T` new tab · `Ctrl+W` close · `Ctrl+Tab` next tab · `Ctrl+L` address bar · `Ctrl+K` / `Ctrl+E` search (VMA Search bar on VMA pages) · `Ctrl+\` split view · `Ctrl+Shift+V` clipboard · `Ctrl+Shift+E` AI · `Ctrl+Shift+D` download all · `Ctrl+Shift+S` ScrapBook · `Ctrl+D` add favourite · `Alt+1…9` favourites · `Alt+Enter` open in new tab · `Ctrl+F` find · `F5` reload · `F12` dev tools.

## How it's put together

```
ui/                      browser chrome (tabs, address bar, panels) + new-tab page
src-tauri/
  src/browser.rs         window, one WebView2 per tab, layout, pre-loaded ("warm") pages, address-bar parsing
  src/content.rs         commands called from pages: indexing + one-level-down crawl, tab titles, shortcuts
  src/indexer.rs         tantivy full-text index (exact + prefix search, highlighted snippets)
  src/extract.rs         HTML / PDF text extraction
  src/docx.rs            Word → HTML / text          src/sheets.rs   Excel/CSV → HTML grid / text
  src/viewer.rs          rbdoc:// document viewer    src/downloads.rs  catches "download" responses for the viewer
  src/launcher.rs        Explorer / program launching and the permission prompt
  src/autologin.rs       credential store, autofill, "save this login?"
  src/history.rs         SQLite history (suggestions, most-used pages) + crawl bookkeeping
  scripts/content.js     injected into every tab     scripts/autofill.js  injected only on matching login pages
  capabilities/*.json    what each webview may call
```

## Security model (worth reading before rollout)

* Web pages can call only six commands: two that feed the index (the page and the pages it links to), report their title, forward shortcuts (including "open link in new tab", rate-limited), ask to open a file link, and offer a login to save. Rust checks each one against the tab's **real** URL. A page cannot index content for another site or read saved passwords.
* A saved password is injected only when the tab's current origin matches exactly. The tab must be on **https**, or plain http on a host you marked as trusted. Auto-submit is rate-limited, so a wrong password can't cause a login loop.
* Shortcut words are only given to intranet pages (unless you switch on *all sites*), so outside websites never see your saved texts. The clipboard history is stored locally only.
* LocalSend listens on port 53317 (plain HTTP, like LocalSend's "encryption off" mode), by default only on Wi-Fi and the PC hotspot. Anyone on that Wi-Fi can send you text or files, but nothing runs or uploads without your click. The PC hotspot is protected by its Windows password. Note that Windows hotspot clients can reach the networks the PC shares (Windows NAT), so check that this is allowed on your ship / company network.
* The password vault key is kept next to the vault so the folder can move between PCs: anyone who copies `FerroData` can read the saved passwords. Keep the pen drive safe.
* Programs never run from a web page without a prompt unless you choose *Run without asking on trusted hosts* or allow-list that program's path.
* The crawler skips links containing `logout`, `delete`, `remove`, `action=`, `/api/` and similar, because some intranet "links" perform actions. You can extend the list in Settings.

## Data locations

**Portable (default when the exe is in a normal folder or on a pen drive):** everything is in `FerroData` next to `ferro-browser.exe`. The first portable start copies your existing data from the profile folders below.

**Installed under Program Files:** `%APPDATA%\dev.ferro.browser\` holds settings, favourites, login metadata and the session. `%LOCALAPPDATA%\dev.ferro.browser\` holds the search index, history, the WebView2 profile/cache and document previews.
