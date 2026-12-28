package tv.send;

import android.app.*;
import android.content.*;
import android.graphics.*;
import android.net.Uri;
import android.os.*;
import android.view.*;
import android.widget.*;
import java.io.File;
import java.net.*;
import java.util.*;

public class MainActivity extends Activity {
    private Server server;
    private TextView info;
    private ListView list;
    private File dir;
    private File[] files = new File[0];
    private Dialog viewer;

    @Override public void onCreate(Bundle b) {
        super.onCreate(b);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        dir = getExternalFilesDir(null);
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(60, 40, 60, 40);
        info = new TextView(this);
        info.setTextSize(24);
        list = new ListView(this);
        box.addView(info);
        box.addView(list, new LinearLayout.LayoutParams(-1, 0, 1));
        setContentView(box);
        list.setOnItemClickListener((p, v, i, id) -> open(files[i]));
        list.setOnItemLongClickListener((p, v, i, id) -> {
            File f = files[i];
            new AlertDialog.Builder(this).setTitle("Delete " + f.getName() + "?")
                .setPositiveButton("Delete", (d, w) -> { f.delete(); refresh(); })
                .setNegativeButton("Keep", null).show();
            return true;
        });
    }

    @Override protected void onStart() {
        super.onStart();
        if (server == null) server = new Server(dir, () -> runOnUiThread(this::refresh));
        try { server.start(8080); }
        catch (Exception e) { Toast.makeText(this, "Could not start: " + e.getMessage(), Toast.LENGTH_LONG).show(); }
        refresh();
    }

    // Keeps receiving while open; stops when you leave the app.
    @Override protected void onStop() { super.onStop(); server.stop(); }

    private static String address() {
        try {
            for (NetworkInterface n : Collections.list(NetworkInterface.getNetworkInterfaces()))
                for (InetAddress a : Collections.list(n.getInetAddresses()))
                    if (a instanceof Inet4Address && a.isSiteLocalAddress()) return a.getHostAddress();
        } catch (Exception e) { /* no network */ }
        return null;
    }

    private void refresh() {
        String ip = address();
        File[] all = dir.listFiles(f -> f.isFile() && !f.getName().startsWith("."));
        files = all == null ? new File[0] : all;
        Arrays.sort(files, (a, b) -> Long.compare(b.lastModified(), a.lastModified()));
        info.setText((ip == null ? "Connect the TV to Wi-Fi, then reopen this app."
            : "On your iPhone, open Safari and go to  http://" + ip + ":8080\nPIN:  " + server.pin)
            + "\n" + (files.length == 0 ? "No files yet." : "OK opens a file. Hold OK to delete."));
        String[] names = new String[files.length];
        for (int i = 0; i < files.length; i++)
            names[i] = files[i].getName() + "   (" + Math.max(1, files[i].length() / 1024 / 1024) + " MB)";
        list.setAdapter(new ArrayAdapter<>(this, android.R.layout.simple_list_item_1, names));
    }

    private void open(File f) {
        String type = Files.type(f.getName());
        if (type.startsWith("video/") || type.startsWith("audio/")) {
            VideoView v = new VideoView(this);
            MediaController controls = new MediaController(this);
            v.setMediaController(controls);
            v.setVideoPath(f.getAbsolutePath());
            show(v);
            v.start();
        } else if (type.startsWith("image/")) {
            BitmapFactory.Options o = new BitmapFactory.Options();
            o.inJustDecodeBounds = true;
            BitmapFactory.decodeFile(f.getAbsolutePath(), o);
            o.inSampleSize = 1;
            while (Math.max(o.outWidth, o.outHeight) / o.inSampleSize > 1920) o.inSampleSize *= 2;
            o.inJustDecodeBounds = false;
            ImageView v = new ImageView(this);
            v.setImageBitmap(BitmapFactory.decodeFile(f.getAbsolutePath(), o));
            show(v);
        } else {
            Intent i = new Intent(Intent.ACTION_VIEW)
                .setDataAndType(Uri.parse("content://tv.send.files/" + Uri.encode(f.getName())), type)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            try { startActivity(i); }
            catch (Exception e) { Toast.makeText(this, "No app on this TV can open that file.", Toast.LENGTH_LONG).show(); }
        }
    }

    private void show(View v) {
        viewer = new Dialog(this, android.R.style.Theme_Black_NoTitleBar_Fullscreen);
        FrameLayout f = new FrameLayout(this);
        f.addView(v, new FrameLayout.LayoutParams(-1, -1, Gravity.CENTER));
        viewer.setContentView(f);
        viewer.show();
    }
}
