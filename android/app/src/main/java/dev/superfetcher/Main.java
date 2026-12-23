package dev.superfetcher;

import android.Manifest;
import android.annotation.SuppressLint;
import android.app.*;
import android.content.*;
import android.content.res.Configuration;
import android.graphics.Insets;
import android.media.MediaScannerConnection;
import android.net.Uri;
import android.os.*;
import android.view.*;
import android.webkit.*;
import android.widget.Toast;
import android.database.Cursor;
import android.provider.OpenableColumns;
import java.util.*;
import java.util.regex.*;
import org.json.*;

/** The same page as on a computer, shown by the engine on this phone. */
public class Main extends Activity {
    private WebView page;
    private android.widget.FrameLayout frame;
    /** A film that fills the screen, and what to call when it no longer does. */
    private View film;
    private WebChromeClient.CustomViewCallback filmOver;
    private ValueCallback<Uri[]> picking;
    /** What to tell the page once it is there. */
    private String later;

    @SuppressLint("SetJavaScriptEnabled")
    @Override protected void onCreate(Bundle old) {
        super.onCreate(old);
        page = new WebView(this);
        page.setBackgroundColor(0);
        page.getSettings().setJavaScriptEnabled(true);
        page.getSettings().setDomStorageEnabled(true);
        page.addJavascriptInterface(new Droid(), "droid");
        page.setWebViewClient(new WebViewClient() {
            // Only the engine's own page is shown here. Everything else belongs in a browser.
            @Override public boolean shouldOverrideUrlLoading(WebView w, WebResourceRequest r) {
                if ("127.0.0.1".equals(r.getUrl().getHost())) return false;
                try { startActivity(new Intent(Intent.ACTION_VIEW, r.getUrl())); } catch (ActivityNotFoundException e) { }
                return true;
            }
            @Override public void onPageFinished(WebView w, String url) {
                if (later != null) w.evaluateJavascript(later, null);
                later = null;
            }
        });
        page.getSettings().setMediaPlaybackRequiresUserGesture(false);
        page.setWebChromeClient(new WebChromeClient() {
            @Override public void onShowCustomView(View v, CustomViewCallback over) {
                if (film != null) { over.onCustomViewHidden(); return; }
                film = v; filmOver = over;
                v.setBackgroundColor(0xFF000000);
                ((ViewGroup) getWindow().getDecorView()).addView(v, new ViewGroup.LayoutParams(-1, -1));
                if (Build.VERSION.SDK_INT >= 30) getWindow().getInsetsController().hide(WindowInsets.Type.systemBars());
                getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            }
            @Override public void onHideCustomView() { small(); }
            @Override public boolean onShowFileChooser(WebView w, ValueCallback<Uri[]> to, FileChooserParams p) {
                if (picking != null) picking.onReceiveValue(null);
                picking = to;
                try {
                    startActivityForResult(new Intent(Intent.ACTION_GET_CONTENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*").putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true), 2);
                } catch (ActivityNotFoundException e) {
                    picking = null;
                    return false;
                }
                return true;
            }
        });
        // A web page ignores the padding of its own view, so a frame around it keeps the clock and the bars free.
        frame = new android.widget.FrameLayout(this);
        frame.addView(page);
        frame.setOnApplyWindowInsetsListener((v, all) -> {
            if (Build.VERSION.SDK_INT >= 30) {
                Insets i = all.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.ime() | WindowInsets.Type.displayCutout());
                v.setPadding(i.left, i.top, i.right, i.bottom);
                return WindowInsets.CONSUMED;
            }
            return v.onApplyWindowInsets(all);
        });
        setContentView(frame);
        bars(getResources().getConfiguration());
        if (Build.VERSION.SDK_INT <= 29) requestPermissions(new String[] { Manifest.permission.WRITE_EXTERNAL_STORAGE }, 1);
        else if (Build.VERSION.SDK_INT >= 33) requestPermissions(new String[] { Manifest.permission.POST_NOTIFICATIONS }, 1);
        startService(new Intent(this, Engine.class));
        Engine.address.whenComplete((at, e) -> runOnUiThread(() -> {
            if (e == null) page.loadUrl(at);
            else say(String.valueOf(e.getMessage()));
        }));
        if (old == null) take(getIntent());
    }

    /** The site itself in a window of its own, to log in there. What it then knows this phone by stays in this app,
        for finding what only people who are logged in can see. This window cannot talk to the engine. */
    @SuppressLint("SetJavaScriptEnabled")
    private void door(Uri at, String close) {
        String host = at.getHost();
        if (host == null || !"https".equals(at.getScheme())) return;
        String[] names = host.toLowerCase(Locale.ROOT).split("\\.");
        if (names.length < 2) return;
        String base = names[names.length - 2] + "." + names[names.length - 1];
        Dialog d = new Dialog(this, android.R.style.Theme_DeviceDefault_DayNight);
        d.requestWindowFeature(Window.FEATURE_NO_TITLE);
        WebView w = new WebView(this);
        w.getSettings().setJavaScriptEnabled(true);
        w.getSettings().setDomStorageEnabled(true);
        w.setWebViewClient(new WebViewClient() {
            @Override public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest r) { return !"https".equals(r.getUrl().getScheme()); }
        });
        android.widget.Button b = new android.widget.Button(this);
        b.setText(close);
        b.setOnClickListener(v -> d.dismiss());
        android.widget.LinearLayout all = new android.widget.LinearLayout(this);
        all.setOrientation(android.widget.LinearLayout.VERTICAL);
        all.addView(w, new android.widget.LinearLayout.LayoutParams(-1, 0, 1));
        all.addView(b, new android.widget.LinearLayout.LayoutParams(-1, -2));
        all.setFitsSystemWindows(true);
        d.setContentView(all);
        d.setOnKeyListener((x, key, e) -> {
            if (key != KeyEvent.KEYCODE_BACK || e.getAction() != KeyEvent.ACTION_UP || !w.canGoBack()) return false;
            w.goBack();
            return true;
        });
        d.setOnDismissListener(x -> {
            String said = CookieManager.getInstance().getCookie("https://www." + base + "/");
            StringBuilder list = new StringBuilder("# Netscape HTTP Cookie File\n");
            long until = System.currentTimeMillis() / 1000 + 180L * 86400;
            for (String c : said == null ? new String[0] : said.split("; ")) {
                int n = c.indexOf('=');
                if (n > 0) list.append('.').append(base).append("\tTRUE\t/\tTRUE\t").append(until).append('\t').append(c, 0, n).append('\t').append(c.substring(n + 1)).append('\n');
            }
            java.io.File dir = new java.io.File(getFilesDir(), "logins");
            dir.mkdirs();
            try (java.io.FileWriter f = new java.io.FileWriter(new java.io.File(dir, base + ".txt"))) { f.write(list.toString()); } catch (java.io.IOException e) { say(String.valueOf(e.getMessage())); }
            w.destroy();
            tell("loggedIn()");
        });
        w.loadUrl("https://www." + base + "/");
        d.show();
        d.getWindow().setLayout(-1, -1);
    }

    private void small() {
        if (film == null) return;
        ((ViewGroup) getWindow().getDecorView()).removeView(film);
        film = null;
        if (Build.VERSION.SDK_INT >= 30) getWindow().getInsetsController().show(WindowInsets.Type.systemBars());
        getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        filmOver.onCustomViewHidden();
    }

    /** Back leaves a film first, then what lies over the page, then the app. */
    @Override public void onBackPressed() {
        if (film != null) { small(); return; }
        page.evaluateJavascript("(d => d ? (d.close(), 1) : 0)([...document.querySelectorAll('dialog[open]')].pop())", r -> { if (!"1".equals(r)) super.onBackPressed(); });
    }

    @Override protected void onActivityResult(int code, int result, Intent i) {
        super.onActivityResult(code, result, i);
        if (code != 2 || picking == null) return;
        picking.onReceiveValue(result == RESULT_OK && i != null ? files(i).toArray(new Uri[0]) : null);
        picking = null;
    }

    private static List<Uri> files(Intent i) {
        List<Uri> all = new ArrayList<>();
        ClipData c = i.getClipData();
        for (int n = 0; c != null && n < c.getItemCount(); n++) if (c.getItemAt(n).getUri() != null) all.add(c.getItemAt(n).getUri());
        if (all.isEmpty() && i.getData() != null) all.add(i.getData());
        return all;
    }

    /** The phone hears other devices only while this is on screen, or their calls would wake it all day. */
    @Override protected void onResume() { super.onResume(); Engine.listen(this, true); }
    @Override protected void onPause() { super.onPause(); Engine.listen(this, false); }

    private void tell(String js) {
        if (page.getProgress() == 100 && page.getUrl() != null) page.evaluateJavascript(js, null);
        else later = js;
    }

    /** Files shared from another app: the page asks which device gets them. */
    private void give(List<Uri> all) {
        JSONArray list = new JSONArray();
        for (Uri u : all) {
            // Only what the other app hands over, never a path into our own folder.
            if (!"content".equals(u.getScheme())) continue;
            try (Cursor c = getContentResolver().query(u, new String[] { OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE }, null, null, null)) {
                if (c == null || !c.moveToFirst()) continue;
                long size = c.isNull(1) ? -1 : c.getLong(1);
                if (size < 0) try (android.content.res.AssetFileDescriptor f = getContentResolver().openAssetFileDescriptor(u, "r")) { size = f.getLength(); }
                if (size < 0) continue;
                shared.put(u.toString(), u);
                list.put(new JSONObject().put("name", c.isNull(0) ? "file" : c.getString(0)).put("size", size).put("uri", u.toString()));
            } catch (Exception e) { /* gone, or not ours to read */ }
        }
        if (list.length() == 0) say("That cannot be sent"); else tell("shared(" + list + ")");
    }
    private final Map<String, Uri> shared = new java.util.concurrent.ConcurrentHashMap<>();

    @Override public void onConfigurationChanged(Configuration now) {
        super.onConfigurationChanged(now);
        bars(now);
    }

    /** The bars at the top and bottom are part of the page: its color, and a clock you can read on it. */
    private void bars(Configuration now) {
        if (Build.VERSION.SDK_INT < 30) return;
        boolean night = (now.uiMode & Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES;
        bars(night ? 0xFF131315 : 0xFFFBFBFC, night);
    }
    private void bars(int paper, boolean night) {
        if (Build.VERSION.SDK_INT < 30) return;
        int both = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
        page.setBackgroundColor(paper);
        frame.setBackgroundColor(paper);
        getWindow().setStatusBarColor(paper);
        getWindow().setNavigationBarColor(paper);
        getWindow().getInsetsController().setSystemBarsAppearance(night ? 0 : both, both);
    }

    @Override protected void onNewIntent(Intent i) {
        super.onNewIntent(i);
        startService(new Intent(this, Engine.class));
        take(i);
    }

    /** A shared text may hold several links and words around them. */
    private void take(Intent i) {
        if (Intent.ACTION_SEND_MULTIPLE.equals(i.getAction()) || Intent.ACTION_SEND.equals(i.getAction()) && i.hasExtra(Intent.EXTRA_STREAM)) {
            give(files(i));
            return;
        }
        String text = Intent.ACTION_SEND.equals(i.getAction()) ? i.getStringExtra(Intent.EXTRA_TEXT) : Intent.ACTION_VIEW.equals(i.getAction()) ? i.getDataString() : null;
        if (text == null) return;
        JSONArray urls = new JSONArray();
        Matcher m = Pattern.compile("(https?://|magnet:\\?)\\S+").matcher(text);
        while (m.find()) urls.put(m.group());
        if (urls.length() == 0) {
            if (Intent.ACTION_SEND.equals(i.getAction())) tell("shared([], " + JSONObject.quote(text) + ")");
            else say("There is no link in that");
            return;
        }
        // One link: the page shows what it leads to, and what to choose from.
        if (urls.length() == 1 && Intent.ACTION_SEND.equals(i.getAction())) {
            tell("throwIn(" + JSONObject.quote(urls.optString(0)) + ")");
            return;
        }
        new Thread(() -> {
            try {
                Engine.ask("add", new JSONObject().put("urls", urls).toString());
            } catch (Exception e) {
                runOnUiThread(() -> say("Superfetcher did not answer. Open it and try again"));
            }
        }).start();
    }

    private final java.util.concurrent.ExecutorService staging = java.util.concurrent.Executors.newSingleThreadExecutor();

    private void say(String text) { Toast.makeText(this, text, Toast.LENGTH_LONG).show(); }

    /** What the page asks the phone to do. */
    class Droid {
        /** Brings a shared file to the engine, which passes it on while it comes in. */
        @JavascriptInterface public void stage(String key, int n, String uri) {
            Uri u = shared.get(uri);
            if (u == null || !key.matches("[0-9a-f]{32}")) return;
            staging.execute(() -> {
                try (java.io.InputStream in = getContentResolver().openInputStream(u); android.content.res.AssetFileDescriptor f = getContentResolver().openAssetFileDescriptor(u, "r")) {
                    Engine.put("stage?key=" + key + "&n=" + n, in, f.getLength());
                } catch (Exception e) {
                    runOnUiThread(() -> say("A file could not be read"));
                }
            });
        }
        @JavascriptInterface public void login(String url, String close) { runOnUiThread(() -> door(Uri.parse(url), close)); }
        /** The page was painted in this color. */
        @JavascriptInterface public void paper(String color, boolean night) {
            runOnUiThread(() -> { try { bars(android.graphics.Color.parseColor(color), night); } catch (IllegalArgumentException e) { /* leave it */ } });
        }
        @JavascriptInterface public void play(String at, String kind) {
            runOnUiThread(() -> {
                try { startActivity(new Intent(Intent.ACTION_VIEW).setDataAndType(Uri.parse(at), kind)); } catch (ActivityNotFoundException e) { say("No app on this phone plays this"); }
            });
        }
        @JavascriptInterface public void open(String path) {
            // The scanner also gives the address that other apps may read it by.
            MediaScannerConnection.scanFile(Main.this, new String[] { path }, null, (p, uri) -> runOnUiThread(() -> {
                if (uri == null) { folder(path); return; }
                try {
                    startActivity(new Intent(Intent.ACTION_VIEW).setDataAndType(uri, getContentResolver().getType(uri)).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION));
                } catch (ActivityNotFoundException e) {
                    say("No app on this phone opens this file");
                }
            }));
        }
        @JavascriptInterface public void folder(String path) {
            runOnUiThread(() -> {
                try { startActivity(new Intent(DownloadManager.ACTION_VIEW_DOWNLOADS)); } catch (ActivityNotFoundException e) { say("It is in Downloads"); }
            });
        }
    }
}
