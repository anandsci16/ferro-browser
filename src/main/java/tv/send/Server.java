package tv.send;

import java.io.*;
import java.net.*;
import java.util.Random;

/** Tiny upload server: a phone on the same Wi-Fi opens the page and sends files. */
public class Server {
    private final File dir;
    private final Runnable changed;
    private ServerSocket socket;
    private int wrong;
    public volatile String pin = newPin();

    public Server(File dir, Runnable changed) { this.dir = dir; this.changed = changed; }

    private static String newPin() { return String.valueOf(1000 + new java.security.SecureRandom().nextInt(9000)); }

    public int start(int port) throws IOException {
        socket = new ServerSocket();
        socket.setReuseAddress(true);
        socket.bind(new InetSocketAddress(port));
        ServerSocket s = socket;
        new Thread(() -> {
            while (!s.isClosed()) {
                try {
                    Socket c = s.accept();
                    new Thread(() -> serve(c)).start();
                } catch (IOException e) { /* closed */ }
            }
        }).start();
        return s.getLocalPort();
    }

    public void stop() { try { if (socket != null) socket.close(); } catch (IOException e) { /* ignore */ } }

    private synchronized boolean allowed(String given) {
        if (pin.equals(given)) { wrong = 0; return true; }
        if (++wrong >= 10) { pin = newPin(); wrong = 0; changed.run(); } // stops guessing
        return false;
    }

    private static String line(InputStream in) throws IOException {
        ByteArrayOutputStream b = new ByteArrayOutputStream();
        for (int c; (c = in.read()) != -1 && c != '\n'; ) {
            if (c != '\r') b.write(c);
            if (b.size() > 8192) throw new IOException("header too long");
        }
        return b.toString("UTF-8");
    }

    private void serve(Socket c) {
        try (Socket s = c) {
            s.setSoTimeout(30000);
            InputStream in = new BufferedInputStream(s.getInputStream());
            String[] first = line(in).split(" ");
            if (first.length < 2) return;
            long length = -1;
            for (String h; !(h = line(in)).isEmpty(); )
                if (h.toLowerCase().startsWith("content-length:")) length = Long.parseLong(h.substring(15).trim());
            String path = first[1], query = "";
            int q = path.indexOf('?');
            if (q >= 0) { query = path.substring(q + 1); path = path.substring(0, q); }
            String given = "", name = "";
            for (String part : query.split("&")) {
                if (part.startsWith("pin=")) given = URLDecoder.decode(part.substring(4), "UTF-8");
                if (part.startsWith("name=")) name = URLDecoder.decode(part.substring(5), "UTF-8");
            }
            OutputStream out = s.getOutputStream();
            if (first[0].equals("GET") && path.equals("/")) reply(out, "200 OK", "text/html", PAGE);
            else if (path.equals("/check")) {
                if (allowed(given)) reply(out, "200 OK", "text/plain", "ok"); else reply(out, "403 Forbidden", "text/plain", "Wrong PIN");
            } else if (first[0].equals("POST") && path.equals("/up")) {
                if (!allowed(given)) reply(out, "403 Forbidden", "text/plain", "Wrong PIN");
                else if (length < 0) reply(out, "411 Length Required", "text/plain", "No length");
                else if (length > dir.getUsableSpace() - 50_000_000L) reply(out, "507 Insufficient Storage", "text/plain", "Not enough space on the TV");
                else { save(in, name, length); reply(out, "200 OK", "text/plain", "Saved"); changed.run(); }
            } else reply(out, "404 Not Found", "text/plain", "Not found");
        } catch (Exception e) { /* dropped connection */ }
    }

    private void save(InputStream in, String name, long length) throws IOException {
        name = name.replaceAll("[\\\\/:*?\"<>|\\p{Cntrl}]", "_");
        if (name.length() > 100) name = name.substring(name.length() - 100);
        if (name.isEmpty() || name.startsWith(".")) name = "file" + name;
        File part = File.createTempFile(".upload", ".part", dir);
        try {
            try (OutputStream f = new FileOutputStream(part)) {
                byte[] buf = new byte[65536];
                while (length > 0) {
                    int n = in.read(buf, 0, (int) Math.min(buf.length, length));
                    if (n < 0) throw new EOFException();
                    f.write(buf, 0, n);
                    length -= n;
                }
            }
            synchronized (this) {
                File to = new File(dir, name);
                for (int i = 2; to.exists(); i++) to = new File(dir, i + "-" + name);
                if (!part.renameTo(to)) throw new IOException("rename failed");
            }
        } finally { part.delete(); }
    }

    private static void reply(OutputStream out, String status, String type, String body) throws IOException {
        byte[] b = body.getBytes("UTF-8");
        out.write(("HTTP/1.1 " + status + "\r\nContent-Type: " + type + "; charset=utf-8\r\nContent-Length: " + b.length
            + "\r\nConnection: close\r\n\r\n").getBytes("UTF-8"));
        out.write(b);
        out.flush();
    }

    private static final String PAGE = "<!doctype html><meta name=viewport content='width=device-width,initial-scale=1'><title>Send to TV</title>"
        + "<style>body{font:18px system-ui;max-width:420px;margin:auto;padding:20px}input,button{font:inherit;width:100%;padding:14px;margin:6px 0;box-sizing:border-box}</style>"
        + "<h2>Send to TV</h2><input id=p inputmode=numeric placeholder='PIN shown on TV'><input id=f type=file multiple><button id=b>Send</button><p id=s></p>"
        + "<script>b.onclick=async()=>{const list=[...f.files],pin=encodeURIComponent(p.value.trim());if(!list.length){s.textContent='Choose a file first.';return}b.disabled=true;"
        + "try{const c=await fetch('/check?pin='+pin);if(!c.ok)throw new Error(await c.text());"
        + "for(let i=0;i<list.length;i++){await new Promise((ok,no)=>{const x=new XMLHttpRequest();x.open('POST','/up?pin='+pin+'&name='+encodeURIComponent(list[i].name));"
        + "x.upload.onprogress=e=>s.textContent='File '+(i+1)+' of '+list.length+': '+Math.round(100*e.loaded/e.total)+'%';"
        + "x.onload=()=>x.status==200?ok():no(new Error(x.responseText));x.onerror=()=>no(new Error('Connection lost'));x.send(list[i])})}"
        + "s.textContent='Done. Sent '+list.length+'.'}catch(e){s.textContent=e.message}b.disabled=false}</script>";
}
