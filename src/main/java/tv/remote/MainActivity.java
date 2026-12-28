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
    private static final String HOME = "file:///android_asset/home.html";
    private static final String SEARCH = "https://duckduckgo.com/?q=";
    private static final String[] ADS = {"doubleclick.net", "googlesyndication.com", "googleadservices.com",
        "google-analytics.com", "trafficjunky.net", "exoclick.com", "exosrv.com", "juicyads.com", "popads.net", "trafficstars.com"};
    private LinearLayout bar;
    private EditText address;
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
        android.webkit.CookieManager.getInstance().setAcceptThirdPartyCookies(web, true); // keeps sign-ins such as age checks
        s.setDomStorageEnabled(true);
        s.setMediaPlaybackRequiresUserGesture(false);
        s.setUseWideViewPort(true);
        s.setLoadWithOverviewMode(true);
        s.setTextZoom(115); // readable from the sofa
        s.setSupportMultipleWindows(true); // with no onCreateWindow handler, pop-up ads stay closed
        web.setWebViewClient(new WebViewClient() {
            @Override public WebResourceResponse shouldInterceptRequest(WebView v, WebResourceRequest r) {
                String host = r.getUrl().getHost();
                if (host != null) for (String ad : ADS) if (host.equals(ad) || host.endsWith("." + ad))
                    return new WebResourceResponse("text/plain", "utf-8", new ByteArrayInputStream(new byte[0]));
                return null;
            }
            @Override public void onPageFinished(WebView v, String url) {
                inject();
                if (!address.hasFocus()) address.setText(url.startsWith("file:") ? "" : url);
            }
            @Override public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest r) {
                String p = r.getUrl().getScheme();
                return !("http".equals(p) || "https".equals(p)); // ignore app links
            }
        });
        web.setWebChromeClient(new WebChromeClient() {
            @Override public void onProgressChanged(WebView v, int done) { if (done >= 70) inject(); } // don't wait for ads
            @Override public void onShowCustomView(View v, CustomViewCallback cb) {
                video = v; videoDone = cb;
                web.requestFocus();
                root.addView(v, new FrameLayout.LayoutParams(-1, -1));
                cursor.bringToFront();
            }
            @Override public void onHideCustomView() {
                if (video != null) root.removeView(video);
                video = null;
            }
        });
        LinearLayout column = new LinearLayout(this);
        column.setOrientation(LinearLayout.VERTICAL);
        column.addView(toolbar(), new LinearLayout.LayoutParams(-1, -2));
        column.addView(web, new LinearLayout.LayoutParams(-1, 0, 1));
        root.addView(column, new FrameLayout.LayoutParams(-1, -1));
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
        web.requestFocus();
    }

    @Override protected void onResume() { super.onResume(); web.onResume(); startPolling(); }
    @Override protected void onPause() { super.onPause(); web.onPause(); android.webkit.CookieManager.getInstance().flush(); poller = null; }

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
            case "type": type(value); break;
        }
    }

    private static String toUrl(String v) {
        v = v.trim();
        if (v.startsWith("http://") || v.startsWith("https://")) return v;
        if (v.contains(".") && !v.contains(" ")) return "https://" + v;
        return SEARCH + Uri.encode(v);
    }

    private void leaveVideo() { if (video != null && videoDone != null) videoDone.onCustomViewHidden(); }

    private float webTop() { return video == null && bar.getVisibility() == View.VISIBLE ? bar.getHeight() : 0; }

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

    private int dp(int v) { return Math.round(v * getResources().getDisplayMetrics().density); }

    private android.graphics.drawable.GradientDrawable shape(int fill, int edge) {
        android.graphics.drawable.GradientDrawable g = new android.graphics.drawable.GradientDrawable();
        g.setColor(fill); g.setStroke(dp(2), edge); g.setCornerRadius(dp(8));
        return g;
    }

    private void style(View v) {
        android.graphics.drawable.StateListDrawable states = new android.graphics.drawable.StateListDrawable();
        states.addState(new int[] {android.R.attr.state_focused}, shape(0xFFFF9900, Color.WHITE));
        states.addState(new int[] {}, shape(0xFF0B57E0, 0xFF4C8DFF));
        v.setBackground(states);
        v.setFocusable(true);
        v.setPadding(dp(14), dp(6), dp(14), dp(6));
    }

    private void button(String label, Runnable action) {
        Button b = new Button(this);
        b.setText(label);
        b.setAllCaps(false);
        b.setTextColor(Color.WHITE);
        b.setMinWidth(0); b.setMinimumWidth(0);
        style(b);
        b.setOnClickListener(v -> action.run());
        LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(-2, dp(42));
        p.setMargins(dp(3), 0, dp(3), 0);
        bar.addView(b, p);
    }

    private View toolbar() {
        bar = new LinearLayout(this);
        bar.setBackgroundColor(0xFF0838A0);
        bar.setPadding(dp(4), dp(5), dp(4), dp(5));
        button("\u2190", () -> { if (web.canGoBack()) web.goBack(); });
        button("Home", () -> web.loadUrl(HOME));
        address = new EditText(this);
        address.setHint("Website or search");
        address.setSingleLine();
        address.setTextColor(Color.WHITE);
        address.setHintTextColor(0xFFBFD6FF);
        address.setSelectAllOnFocus(true);
        address.setShowSoftInputOnFocus(false);
        address.setImeOptions(android.view.inputmethod.EditorInfo.IME_ACTION_GO);
        style(address);
        address.setOnClickListener(v -> ((android.view.inputmethod.InputMethodManager)
            getSystemService(INPUT_METHOD_SERVICE)).showSoftInput(address, 0));
        address.setOnEditorActionListener((v, id, ev) -> { go(); return true; });
        bar.addView(address, new LinearLayout.LayoutParams(0, dp(42), 1));
        button("Go", this::go);
        button("\u21bb", () -> web.reload());
        button("Cursor", () -> { setPointer(!pointer); web.requestFocus(); });
        button("\u26f6", () -> { web.requestFocus(); key("full"); });
        button("\u2630", this::menu);
        return bar;
    }

    private void go() {
        String text = address.getText().toString().trim();
        if (text.isEmpty()) return;
        ((android.view.inputmethod.InputMethodManager) getSystemService(INPUT_METHOD_SERVICE))
            .hideSoftInputFromWindow(address.getWindowToken(), 0);
        web.requestFocus();
        web.loadUrl(toUrl(text));
    }

    private void menu() {
        new AlertDialog.Builder(this).setItems(new String[] {"TV view / site view", "Next video", "Bigger text", "Smaller text", "Hide top bar", "Cloud connection"}, (d, i) -> {
            WebSettings s = web.getSettings();
            if (i == 0) { web.requestFocus(); key("view"); }
            else if (--i == 0) key("next");
            else if (i == 1) s.setTextZoom(Math.min(300, s.getTextZoom() + 15));
            else if (i == 2) s.setTextZoom(Math.max(50, s.getTextZoom() - 15));
            else if (i == 3) showBar(false);
            else settings();
        }).show();
    }

    private void showBar(boolean show) {
        bar.setVisibility(show ? View.VISIBLE : View.GONE);
        if (!show) web.requestFocus();
    }

    private void focusBar() { showBar(true); address.requestFocus(); }

    private void setPointer(boolean on) {
        pointer = on;
        cursor.setVisibility(on ? View.VISIBLE : View.GONE);
        if (on) { x = root.getWidth() / 2f; y = root.getHeight() / 2f; place(); }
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
        web.evaluateJavascript("window.tvKey?tvKey('" + name + "'):false", result -> {
            if ("back".equals(name) && !"true".equals(result)) { if (web.canGoBack()) web.goBack(); else finish(); }
            else if ("\"top\"".equals(result)) focusBar();
            else if ("\"type\"".equals(result)) askText("");
            else if ("\"email\"".equals(result)) askText("email");
            else if ("full".equals(name) && !"true".equals(result)) showBar(false);
        });
    }

    private void type(String text) { web.evaluateJavascript("window.tvType&&tvType(" + JSONObject.quote(text) + ")", null); }

    private void askText(String kind) {
        EditText box = new EditText(this);
        box.setSingleLine();
        if (kind.equals("email")) box.setText(prefs.getString("email", "")); // typed once, then filled in
        new AlertDialog.Builder(this).setTitle("Type here").setView(box)
            .setPositiveButton("OK", (d, w) -> {
                String text = box.getText().toString().trim();
                if (kind.equals("email")) prefs.edit().putString("email", text).apply();
                type(text);
            })
            .setNegativeButton("Cancel", null).show();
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

    @Override public boolean dispatchKeyEvent(KeyEvent e) {
        int k = e.getKeyCode();
        boolean down = e.getAction() == KeyEvent.ACTION_DOWN;
        float step = 25 + Math.min(e.getRepeatCount(), 10) * 6;
        if (k == KeyEvent.KEYCODE_MENU) { // show or hide the top bar
            if (!down) {
                if (video != null) leaveVideo();
                else if (bar.hasFocus()) showBar(false);
                else focusBar();
            }
            return true;
        }
        if (bar.hasFocus()) {
            if (k == KeyEvent.KEYCODE_DPAD_DOWN || k == KeyEvent.KEYCODE_BACK) {
                if (k == KeyEvent.KEYCODE_BACK ? !down : down) web.requestFocus();
                return true;
            }
            return super.dispatchKeyEvent(e);
        }
        if (video != null && k == KeyEvent.KEYCODE_BACK) { if (!down) leaveVideo(); return true; }
        if (!pointer) {
            String name = keyName(k);
            if (name == null) return super.dispatchKeyEvent(e);
            if (k == KeyEvent.KEYCODE_BACK ? !down : down) key(name);
            return true;
        }
        switch (k) {
            case KeyEvent.KEYCODE_DPAD_LEFT: if (down) x = Math.max(0, x - step); break;
            case KeyEvent.KEYCODE_DPAD_RIGHT: if (down) x = Math.min(root.getWidth() - 1, x + step); break;
            case KeyEvent.KEYCODE_DPAD_UP:
                if (down) {
                    if (y - step < webTop()) { if (web.getScrollY() > 0) web.scrollBy(0, -Math.min(120, web.getScrollY())); else if (video == null) focusBar(); }
                    y = Math.max(webTop(), y - step);
                }
                break;
            case KeyEvent.KEYCODE_DPAD_DOWN:
                if (down) { if (y + step > root.getHeight()) web.scrollBy(0, 120); y = Math.min(root.getHeight() - 1, y + step); }
                break;
            case KeyEvent.KEYCODE_DPAD_CENTER:
            case KeyEvent.KEYCODE_ENTER: tap(e.getAction()); return true;
            case KeyEvent.KEYCODE_BACK:
                if (!down) setPointer(false); // Back turns the cursor off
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
            action == KeyEvent.ACTION_DOWN ? MotionEvent.ACTION_DOWN : MotionEvent.ACTION_UP, x, y - (video != null ? 0 : webTop()), 0);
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
