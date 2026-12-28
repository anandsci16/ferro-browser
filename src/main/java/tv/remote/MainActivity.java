package tv.remote;

import android.app.*;
import android.content.*;
import android.graphics.*;
import android.net.Uri;
import android.os.*;
import android.view.*;
import android.webkit.*;
import android.widget.*;
import java.io.*;
import java.net.*;
import org.json.*;

/** Full-screen TV browser with a D-pad mouse pointer, controlled through the cloud relay. */
public class MainActivity extends Activity {
    private static final String HOME = "https://duckduckgo.com";
    private final Handler ui = new Handler(Looper.getMainLooper());
    private WebView web;
    private FrameLayout root;
    private View cursor, video;
    private WebChromeClient.CustomViewCallback videoDone;
    private SharedPreferences prefs;
    private float x = 300, y = 300;
    private boolean pointer; // false: move between tiles like Fire TV; true: mouse pointer
    private volatile Thread poller;

    @Override public void onCreate(Bundle b) {
        super.onCreate(b);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        prefs = getSharedPreferences("tv", MODE_PRIVATE);
        root = new FrameLayout(this);
        web = new WebView(this);
        WebSettings s = web.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setMediaPlaybackRequiresUserGesture(false);
        s.setUseWideViewPort(true);
        s.setLoadWithOverviewMode(true);
        s.setTextZoom(130); // readable from the sofa
        s.setSupportMultipleWindows(true); // with no onCreateWindow handler, pop-up ads stay closed
        web.setWebViewClient(new WebViewClient() {
            @Override public void onPageFinished(WebView v, String url) { inject(); }
            @Override public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest r) {
                String p = r.getUrl().getScheme();
                return !("http".equals(p) || "https".equals(p)); // ignore app links
            }
        });
        web.setWebChromeClient(new WebChromeClient() {
            @Override public void onShowCustomView(View v, CustomViewCallback cb) {
                video = v; videoDone = cb;
                root.addView(v, new FrameLayout.LayoutParams(-1, -1));
                cursor.bringToFront();
            }
            @Override public void onHideCustomView() {
                if (video != null) root.removeView(video);
                video = null;
            }
        });
        root.addView(web, new FrameLayout.LayoutParams(-1, -1));
        cursor = new View(this) {
            @Override protected void onDraw(Canvas c) {
                Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);
                p.setColor(0xFFFF9900); c.drawCircle(18, 18, 14, p);
                p.setColor(Color.BLACK); c.drawCircle(18, 18, 5, p);
            }
        };
        root.addView(cursor, new FrameLayout.LayoutParams(36, 36));
        setContentView(root);
        cursor.setVisibility(View.GONE);
        place();
        web.loadUrl(HOME);
        if (prefs.getString("server", "").isEmpty()) settings();
    }

    @Override protected void onResume() { super.onResume(); web.onResume(); startPolling(); }
    @Override protected void onPause() { super.onPause(); web.onPause(); poller = null; }

    private void startPolling() {
        Thread t = new Thread(() -> {
            long after = -1;
            while (poller == Thread.currentThread()) {
                String server = prefs.getString("server", ""), key = prefs.getString("key", "");
                try {
                    if (!server.isEmpty()) {
                        HttpURLConnection c = (HttpURLConnection) new URL(server + "/api/next?after=" + after).openConnection();
                        c.setRequestProperty("x-key", key);
                        c.setConnectTimeout(8000);
                        c.setReadTimeout(8000);
                        try (BufferedReader in = new BufferedReader(new InputStreamReader(c.getInputStream(), "UTF-8"))) {
                            JSONObject o = new JSONObject(in.readLine());
                            after = o.getLong("last");
                            JSONArray list = o.getJSONArray("commands");
                            for (int i = 0; i < list.length(); i++) {
                                JSONObject m = list.getJSONObject(i);
                                String a = m.getString("action"), v = m.optString("value");
                                ui.post(() -> run(a, v));
                            }
                        } finally { c.disconnect(); }
                    }
                } catch (Exception e) { /* offline or wrong password: retry */ }
                SystemClock.sleep(2000);
            }
        });
        poller = t;
        t.start();
    }

    private void run(String action, String value) {
        switch (action) {
            case "open": leaveVideo(); web.loadUrl(toUrl(value)); break;
            case "back": if (web.canGoBack()) web.goBack(); break;
            case "forward": if (web.canGoForward()) web.goForward(); break;
            case "reload": web.reload(); break;
            case "home": leaveVideo(); web.loadUrl(HOME); break;
            case "scroll_down": web.pageDown(false); break;
            case "scroll_up": web.pageUp(false); break;
            case "zoom":
                try { web.getSettings().setTextZoom(Math.max(50, Math.min(300, Integer.parseInt(value.trim())))); }
                catch (NumberFormatException e) { /* ignore */ }
                break;
            case "play_pause": key("playpause"); break;
            case "next": key("next"); break;
            case "say": say(value); break;
            case "type":
                web.evaluateJavascript("(function(t){var e=document.activeElement;if(e&&'value' in e){"
                    + "var d=Object.getOwnPropertyDescriptor(Object.getPrototypeOf(e),'value');d&&d.set?d.set.call(e,t):e.value=t;"
                    + "e.dispatchEvent(new Event('input',{bubbles:true}))}})(" + JSONObject.quote(value) + ")", null);
                break;
        }
    }

    private static String toUrl(String v) {
        v = v.trim();
        if (v.startsWith("http://") || v.startsWith("https://")) return v;
        if (v.contains(".") && !v.contains(" ")) return "https://" + v;
        return HOME + "/?q=" + Uri.encode(v);
    }

    private void leaveVideo() { if (video != null && videoDone != null) videoDone.onCustomViewHidden(); }

    private void place() { cursor.setX(x - 18); cursor.setY(y - 18); }

    private TextView answer;
    private final Runnable hideAnswer = () -> answer.setVisibility(View.GONE);
    private void say(String text) {
        if (answer == null) {
            answer = new TextView(this);
            answer.setTextSize(24);
            answer.setTextColor(Color.WHITE);
            answer.setBackgroundColor(0xEE111111);
            answer.setPadding(40, 30, 40, 30);
            root.addView(answer, new FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM));
        }
        answer.setText(text);
        answer.setVisibility(View.VISIBLE);
        answer.bringToFront();
        ui.removeCallbacks(hideAnswer);
        ui.postDelayed(hideAnswer, 20000);
    }

    private String tvJs;
    private void inject() {
        if (tvJs == null) {
            try (InputStream in = getAssets().open("tv.js")) {
                ByteArrayOutputStream out = new ByteArrayOutputStream();
                byte[] buf = new byte[4096];
                for (int n; (n = in.read(buf)) > 0; ) out.write(buf, 0, n);
                tvJs = out.toString("UTF-8");
            } catch (IOException e) { return; }
        }
        web.evaluateJavascript(tvJs, null);
    }

    private void key(String name) {
        web.evaluateJavascript("window.tvKey?tvKey('" + name + "'):false", handled -> {
            if ("back".equals(name) && !"true".equals(handled)) { if (web.canGoBack()) web.goBack(); else finish(); }
        });
    }

    private static String keyName(int k) {
        switch (k) {
            case KeyEvent.KEYCODE_DPAD_LEFT: return "left";
            case KeyEvent.KEYCODE_DPAD_RIGHT: return "right";
            case KeyEvent.KEYCODE_DPAD_UP: return "up";
            case KeyEvent.KEYCODE_DPAD_DOWN: return "down";
            case KeyEvent.KEYCODE_DPAD_CENTER:
            case KeyEvent.KEYCODE_ENTER: return "ok";
            case KeyEvent.KEYCODE_BACK: return "back";
            case KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE: return "playpause";
            case KeyEvent.KEYCODE_MEDIA_REWIND: return "rewind";
            case KeyEvent.KEYCODE_MEDIA_FAST_FORWARD: return "forward";
            default: return null;
        }
    }

    private boolean menuHeld;
    @Override public boolean dispatchKeyEvent(KeyEvent e) {
        int k = e.getKeyCode();
        boolean down = e.getAction() == KeyEvent.ACTION_DOWN;
        float step = 25 + Math.min(e.getRepeatCount(), 10) * 6;
        if (k == KeyEvent.KEYCODE_MENU) { // press: switch mode. Hold: connection settings.
            if (down && e.getRepeatCount() == 0) menuHeld = false;
            if (down && e.getRepeatCount() > 0 && !menuHeld) { menuHeld = true; settings(); }
            if (!down && !menuHeld) {
                pointer = !pointer;
                cursor.setVisibility(pointer ? View.VISIBLE : View.GONE);
                Toast.makeText(this, pointer ? "Pointer mode" : "TV mode", Toast.LENGTH_SHORT).show();
            }
            return true;
        }
        if (!pointer && video == null) {
            String name = keyName(k);
            if (name == null) return super.dispatchKeyEvent(e);
            boolean act = k == KeyEvent.KEYCODE_BACK ? !down : down;
            if (act) key(name);
            return true;
        }
        switch (k) {
            case KeyEvent.KEYCODE_DPAD_LEFT: if (down) x = Math.max(0, x - step); break;
            case KeyEvent.KEYCODE_DPAD_RIGHT: if (down) x = Math.min(root.getWidth() - 1, x + step); break;
            case KeyEvent.KEYCODE_DPAD_UP:
                if (down) { if (y - step < 0) web.scrollBy(0, -Math.min(120, web.getScrollY())); y = Math.max(0, y - step); }
                break;
            case KeyEvent.KEYCODE_DPAD_DOWN:
                if (down) { if (y + step > root.getHeight()) web.scrollBy(0, 120); y = Math.min(root.getHeight() - 1, y + step); }
                break;
            case KeyEvent.KEYCODE_DPAD_CENTER:
            case KeyEvent.KEYCODE_ENTER: tap(e.getAction()); return true;
            case KeyEvent.KEYCODE_BACK:
                if (!down) { if (video != null) leaveVideo(); else if (web.canGoBack()) web.goBack(); else finish(); }
                return true;
            case KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE: if (!down) run("play_pause", ""); return true;
            default: return super.dispatchKeyEvent(e);
        }
        place();
        return true;
    }

    private long pressed;
    private void tap(int action) {
        long now = SystemClock.uptimeMillis();
        if (action == KeyEvent.ACTION_DOWN && pressed != 0) return;
        if (action == KeyEvent.ACTION_DOWN) pressed = now;
        MotionEvent m = MotionEvent.obtain(pressed == 0 ? now : pressed, now,
            action == KeyEvent.ACTION_DOWN ? MotionEvent.ACTION_DOWN : MotionEvent.ACTION_UP, x, y, 0);
        m.setSource(InputDevice.SOURCE_TOUCHSCREEN);
        (video != null ? video : web).dispatchTouchEvent(m);
        m.recycle();
        if (action == KeyEvent.ACTION_UP) pressed = 0;
    }

    private void settings() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        EditText server = new EditText(this), key = new EditText(this);
        server.setHint("Worker address, e.g. tv.yourname.workers.dev");
        key.setHint("Password");
        server.setSingleLine(); key.setSingleLine();
        server.setText(prefs.getString("server", ""));
        key.setText(prefs.getString("key", ""));
        box.addView(server); box.addView(key);
        new AlertDialog.Builder(this).setTitle("Connect to your cloud").setView(box)
            .setPositiveButton("Save", (d, w) -> {
                String a = server.getText().toString().trim().replaceAll("^https?://", "").replaceAll("/+$", "");
                prefs.edit().putString("server", a.isEmpty() ? "" : "https://" + a)
                    .putString("key", key.getText().toString().trim()).apply();
            }).show();
    }
}
