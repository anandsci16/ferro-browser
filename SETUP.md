# TV Browser: setup (all from your phone's web browser)

## 0. Check the stick
Fire TV > Settings > My Fire TV > About. It must say **Fire OS**. Vega OS sticks cannot install this app.

## 1. Cloud relay (Cloudflare, free plan)
1. Sign up at dash.cloudflare.com.
2. Storage & databases > D1 > Create database, name it `tvdb`.
3. Workers & Pages > Create > Start with Hello World, name it `tv`, Deploy.
4. Edit code, replace everything with the contents of `worker.js`, Deploy.
5. Worker > Bindings > Add > D1 database: variable name `DB`, database `tvdb`.
6. Worker > Settings > Variables and Secrets > Add secret `KEY`: a long random password, letters and numbers only (30+).

Your phone remote is now at `https://tv.<yourname>.workers.dev`

## 2. Build the TV app (GitHub, free)
1. Create a new **public** repository. Never put your password in it.
2. Add file > Create new file, seven times, typing these full paths and pasting each file's contents:
   - `settings.gradle`
   - `build.gradle`
   - `src/main/AndroidManifest.xml`
   - `src/main/assets/tv.js`
   - `src/main/assets/home.html`
   - `src/main/java/tv/remote/MainActivity.java`
   - `.github/workflows/build.yml`  (add this one last; it starts the build)
3. Actions tab: wait for the green tick. Your download link is
   `https://github.com/<user>/<repo>/releases/download/firetv/tvbrowser.apk`

## 3. Install on the Fire Stick
1. Install **Downloader** from the Amazon Appstore.
2. Settings > My Fire TV > Developer options > allow Downloader to install unknown apps.
   (No Developer options? Open About and press OK on the device name seven times.)
3. In Downloader, enter the download link above and install.
4. Open TV Browser, choose the menu in the top bar, then Cloud connection, and enter your Worker address and password. The Fire TV phone app can type for you.

Rebuilt versions are signed with a new key each time: uninstall the old app before installing an update.

## 4. Connect Claude
In Claude: Settings > Connectors > Add custom connector, name `Fire TV`, URL
`https://tv.<yourname>.workers.dev/mcp/<your KEY>`, no sign-in.
Treat that URL like a password. Then, with TV Browser open on the TV, say: "Open BBC iPlayer on my TV".

## 5. Talking to Claude
- **With your Claude subscription:** after step 4, talk to Claude in the Claude app and say "show the answer on my TV" or "open ... on my TV".
- **One-button Talk on your phone remote (optional):** create an API key at console.anthropic.com, and add it to the Worker as a secret named `ANTHROPIC_KEY`. This is paid per use, separately from a Claude subscription. Then press **Talk to Claude** on the remote page.

For Downloader, you can turn your APK link into a short number code at go.aftvnews.com.

## Using the Fire remote
The top bar has Back, Home, the address box, Go, reload, Cursor, full screen and a menu. Menu shows or hides it; you can also press up at the top of a page.
On a video site the videos appear as big tiles. Arrows move, OK plays full screen. While playing: OK pauses, left/right skip 10 seconds, down is the next video, up the previous one, Back returns to the tiles.
If the tiles hide something you need, choose TV view / site view in the menu.
The mouse pointer is off unless you choose **Cursor**. Cloud connection is in the menu at the right of the bar.
