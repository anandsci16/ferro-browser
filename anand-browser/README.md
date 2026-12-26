# Anand Browser

A simple, light web browser for Windows: tabs, address bar, back / forward / reload / home. No add-ons.

* **Keeps running when you close it.** Closing the window only hides it; the browser stays
  in the background (Task Manager → Background processes, and an icon in the tray, by the
  clock). Click the tray icon, or start Anand Browser again, and it is back instantly with
  your tabs. To stop it completely: right-click the tray icon → **Quit**.
* **Start with Windows** (tray icon → right-click) starts it hidden when you sign in. It shows
  up in Task Manager → Startup apps, where you can also turn it off. It loads no page until you
  open it, so it uses very little memory while it waits.
* Your tabs come back the next time. Typing a word searches Google; typing an intranet name
  you have visited before (e.g. `vma`) opens `http://vma/`; `vma/anything` always does.
* Right-click ⌂ to make the current page the home page.

Keys: `Ctrl+T` new tab · `Ctrl+Shift+T` reopen closed tab · `Ctrl+W` close tab · `Ctrl+Tab` next
tab · `Ctrl+1…9` go to tab · `Ctrl+L` / `Alt+D` / `F6` address bar · `Alt+Enter` (in the address
bar) open in a new tab · `F5` reload · `Alt+←/→` back / forward · `Ctrl +/−/0` zoom ·
middle-click or Ctrl+click a link: open in a background tab.

Built by GitHub Actions (`.github/workflows/build-anand.yml`): download **Anand-Browser-Windows**
from the latest "Build Anand Browser" run.
