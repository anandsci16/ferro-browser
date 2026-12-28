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
2. Add file > Create new file, six times, typing these full paths and pasting each file's contents:
   - `settings.gradle`
   - `build.gradle`
   - `src/main/AndroidManifest.xml`
   - `src/main/assets/tv.js`
   - `src/main/java/tv/remote/MainActivity.java`
   - `.github/workflows/build.yml`  (add this one last; it starts the build)
3. Actions tab: wait for the green tick. Your download link is
   `https://github.com/<user>/<repo>/releases/download/firetv/tvbrowser.apk`

## 3. Install on the Fire Stick
1. Install **Downloader** from the Amazon Appstore.
2. Settings > My Fire TV > Developer options > allow Downloader to install unknown apps.
   (No Developer options? Open About and press OK on the device name seven times.)
3. In Downloader, enter the download link above and install.
4. Open TV Browser, enter your Worker address and password. The Fire TV phone app can type for you.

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
**TV mode** (default): arrows jump between videos and buttons, OK opens. A chosen video fills the screen.
While it plays: OK pauses, left/right skip 10 seconds, down plays the next video, up leaves full screen.
**Pointer mode**: press Menu to switch, for anything TV mode cannot reach (age checks, cookie boxes, embedded players).
Hold Menu to change the connection.
