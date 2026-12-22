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
import java.util.regex.*;
import org.json.*;

/** The same page as on a computer, shown by the engine on this phone. */
public class Main extends Activity {
    private WebView page;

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
        });
        page.setOnApplyWindowInsetsListener((v, all) -> {
            if (Build.VERSION.SDK_INT >= 30) {
                Insets i = all.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.ime() | WindowInsets.Type.displayCutout());
                v.setPadding(i.left, i.top, i.right, i.bottom);
                return WindowInsets.CONSUMED;
            }
            return v.onApplyWindowInsets(all);
        });
        setContentView(page);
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

    @Override public void onConfigurationChanged(Configuration now) {
        super.onConfigurationChanged(now);
        bars(now);
    }

    /** The bars at the top and bottom are part of the page: its color, and a clock you can read on it. */
    private void bars(Configuration now) {
        if (Build.VERSION.SDK_INT < 30) return;
        int both = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
        boolean night = (now.uiMode & Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES;
        int paper = night ? 0xFF131315 : 0xFFFBFBFC;
        page.setBackgroundColor(paper);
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
        String text = Intent.ACTION_SEND.equals(i.getAction()) ? i.getStringExtra(Intent.EXTRA_TEXT) : Intent.ACTION_VIEW.equals(i.getAction()) ? i.getDataString() : null;
        if (text == null) return;
        JSONArray urls = new JSONArray();
        Matcher m = Pattern.compile("(https?://|magnet:\\?)\\S+").matcher(text);
        while (m.find()) urls.put(m.group());
        if (urls.length() == 0) {
            say("There is no link in that");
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

    private void say(String text) { Toast.makeText(this, text, Toast.LENGTH_LONG).show(); }

    /** What the page asks the phone to do. */
    class Droid {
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
