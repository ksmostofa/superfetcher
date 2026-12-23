package dev.superfetcher;

import android.app.*;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.net.wifi.WifiManager;
import android.os.*;
import android.provider.Settings;
import java.io.*;
import java.net.*;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.*;
import org.json.*;

/** Runs the same program as on a computer, and keeps it alive while something downloads. */
public class Engine extends Service {
    /** http://127.0.0.1:port/#token, once it runs. */
    static final CompletableFuture<String> address = new CompletableFuture<>();
    private static java.lang.Process program;
    private final ExecutorService work = Executors.newSingleThreadExecutor();
    private final Handler clock = new Handler(Looper.getMainLooper());
    private boolean front;

    @Override public void onCreate() {
        super.onCreate();
        getSystemService(NotificationManager.class).createNotificationChannel(new NotificationChannel("work", "Downloads in progress", NotificationManager.IMPORTANCE_LOW));
        if (program == null) work.execute(this::begin);
        clock.post(this::look);
    }

    private void begin() {
        try {
            File home = getFilesDir(), to = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS);
            ProcessBuilder b = new ProcessBuilder(getApplicationInfo().nativeLibraryDir + "/libsuperfetcher.so", "app", "--no-open");
            b.directory(home).environment().put("HOME", home.getPath());
            b.environment().put("TMPDIR", getCacheDir().getPath());
            b.environment().put("SUPERFETCHER_DOWNLOADS", to.getPath());
            String name = Settings.Global.getString(getContentResolver(), Settings.Global.DEVICE_NAME);
            b.environment().put("SUPERFETCHER_NAME", name == null || name.isEmpty() ? Build.MODEL : name);
            b.redirectError(new File(getCacheDir(), "log"));
            program = b.start();
            BufferedReader out = new BufferedReader(new InputStreamReader(program.getInputStream()));
            String said = out.readLine();
            if (said == null || !said.startsWith("http")) throw new IOException("The engine did not start");
            address.complete(said);
        } catch (IOException e) {
            address.completeExceptionally(e);
        }
    }

    private static WifiManager.MulticastLock ears;
    /** Android drops what is sent to everyone on the network, unless an app asks to hear it. */
    static void listen(android.content.Context c, boolean on) {
        if (ears == null) {
            ears = c.getApplicationContext().getSystemService(WifiManager.class).createMulticastLock("nearby");
            ears.setReferenceCounted(false);
        }
        if (on) ears.acquire(); else if (ears.isHeld()) ears.release();
    }

    /** Streams a file of known size to the engine. */
    static void put(String path, InputStream in, long size) throws Exception {
        String[] at = address.get(20, TimeUnit.SECONDS).split("#");
        HttpURLConnection c = (HttpURLConnection) new URL(at[0] + "api/" + path).openConnection();
        c.setRequestProperty("X-Token", at[1]);
        c.setDoOutput(true);
        c.setFixedLengthStreamingMode(size);
        try (OutputStream o = c.getOutputStream()) {
            byte[] buf = new byte[1 << 16];
            for (int n; (n = in.read(buf)) > 0; ) o.write(buf, 0, n);
        }
        if (c.getResponseCode() != 200) throw new IOException("The engine said " + c.getResponseCode());
    }

    /** One request to the engine. Not on the main thread. */
    static String ask(String path, String body) throws Exception {
        String[] at = address.get(20, TimeUnit.SECONDS).split("#");
        HttpURLConnection c = (HttpURLConnection) new URL(at[0] + "api/" + path).openConnection();
        c.setConnectTimeout(3000);
        c.setReadTimeout(5000);
        c.setRequestProperty("X-Token", at[1]);
        if (body != null) {
            c.setDoOutput(true);
            byte[] b = body.getBytes(StandardCharsets.UTF_8);
            c.setFixedLengthStreamingMode(b.length);
            c.getOutputStream().write(b);
        }
        try (InputStream in = c.getInputStream(); ByteArrayOutputStream o = new ByteArrayOutputStream()) {
            byte[] buf = new byte[8192];
            for (int n; (n = in.read(buf)) > 0; ) o.write(buf, 0, n);
            return o.toString("UTF-8");
        }
    }

    /** Every two seconds: in front while something moves, out of the way otherwise. */
    private void look() {
        work.execute(() -> {
            int busy = 0;
            long speed = 0, done = 0, total = 0;
            String name = "";
            try {
                JSONArray items = new JSONObject(ask("state", null)).getJSONArray("items");
                for (int i = 0; i < items.length(); i++) {
                    JSONObject x = items.getJSONObject(i);
                    if (!"active".equals(x.optString("state"))) continue;
                    busy++;
                    name = x.optString("name");
                    speed += x.optLong("bytes_per_second");
                    done += x.optLong("done");
                    total += x.optLong("total");
                }
            } catch (Exception e) { /* still starting; look again */ }
            int n = busy;
            String title = n == 1 ? name : n + " downloads", text = android.text.format.Formatter.formatShortFileSize(this, speed) + "/s";
            int percent = total > 0 ? (int) (done * 100 / total) : -1;
            clock.post(() -> show(n > 0, title, text, percent));
        });
        clock.postDelayed(this::look, 2000);
    }

    private void show(boolean busy, String title, String text, int percent) {
        if (!busy) {
            if (front) stopForeground(STOP_FOREGROUND_REMOVE);
            front = false;
            return;
        }
        PendingIntent open = PendingIntent.getActivity(this, 0, new Intent(this, Main.class), PendingIntent.FLAG_IMMUTABLE);
        Notification n = new Notification.Builder(this, "work").setSmallIcon(android.R.drawable.stat_sys_download).setContentTitle(title).setContentText(text)
            .setProgress(100, Math.max(percent, 0), percent < 0).setOngoing(true).setOnlyAlertOnce(true).setContentIntent(open).build();
        try {
            if (Build.VERSION.SDK_INT >= 29) startForeground(1, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
            else startForeground(1, n);
            front = true;
        } catch (RuntimeException e) { /* not allowed from the background; downloads go on while the app is open */ }
    }

    /** Android allows six hours a day in the background. What is left continues when the app opens. */
    @Override public void onTimeout(int id, int type) {
        stopForeground(STOP_FOREGROUND_REMOVE);
        front = false;
        stopSelf();
    }

    @Override public int onStartCommand(Intent i, int flags, int id) { return START_NOT_STICKY; }
    @Override public IBinder onBind(Intent i) { return null; }
    @Override public void onDestroy() { clock.removeCallbacksAndMessages(null); work.shutdown(); }
}
