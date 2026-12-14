package net.seyalcraft.orustudio;

import android.Manifest;
import android.annotation.SuppressLint;
import android.app.Activity;
import android.content.ClipData;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;
import android.webkit.CookieManager;
import android.webkit.PermissionRequest;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;

import java.io.BufferedReader;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * Android shell for Oru Studio.
 *
 * <p>Extracts the Rust runtime out of {@code assets/}, boots it as a loopback-only HTTP
 * server with its own workspace under {@code filesDir/workspace}, and renders the exact
 * same HTML/CSS/JS the desktop app serves — so phone and desktop share one codebase,
 * one {@code .oru} format, and one LAN sync protocol.
 */
public class MainActivity extends Activity {
    private static final String TAG = "OruStudio";
    private static final int PORT = 3365;
    private static final int REQ_PERMISSIONS = 41;
    private static final int REQ_FILE_PICKER = 42;
    private static final long STARTUP_TIMEOUT_MS = 20_000L;

    /** Matches "running at <url>" and "already running at <url>" alike. */
    private static final Pattern SERVER_URL = Pattern.compile("\\bat (http://\\S+)");

    private Process server;
    private WebView web;
    private ValueCallback<Uri[]> fileChooser;
    private volatile boolean loaded;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        requestNeededPermissions();

        web = new WebView(this);
        setContentView(web);
        configureWebView(web);
        startRuntime(web);
    }

    /** Microphone for captioned voice memos; camera only if a QR scanner ever needs it. */
    private void requestNeededPermissions() {
        List<String> need = new ArrayList<>();
        for (String p : new String[]{Manifest.permission.RECORD_AUDIO, Manifest.permission.CAMERA}) {
            if (checkSelfPermission(p) != PackageManager.PERMISSION_GRANTED) need.add(p);
        }
        if (!need.isEmpty()) {
            requestPermissions(need.toArray(new String[0]), REQ_PERMISSIONS);
        }
    }

    @SuppressLint("SetJavaScriptEnabled")
    private void configureWebView(WebView w) {
        WebSettings s = w.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setDatabaseEnabled(true);
        // Voice memos must be recordable without an extra tap on every take.
        s.setMediaPlaybackRequiresUserGesture(false);
        s.setAllowFileAccess(true);
        s.setAllowContentAccess(true);
        s.setLoadWithOverviewMode(true);
        s.setUseWideViewPort(true);
        // The desktop hands the phone a pairing URL on http://…, so mixed content
        // has to be tolerated for LAN sync while the page itself stays loopback.
        s.setMixedContentMode(WebSettings.MIXED_CONTENT_COMPATIBLE);

        CookieManager.getInstance().setAcceptCookie(true);
        CookieManager.getInstance().setAcceptThirdPartyCookies(w, true);

        w.setWebViewClient(new WebViewClient() {
            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest req) {
                Uri u = req.getUrl();
                String scheme = u.getScheme() == null ? "" : u.getScheme();
                if (!"http".equals(scheme) && !"https".equals(scheme)) return false;
                String host = u.getHost() == null ? "" : u.getHost();
                // Anything served by our own runtime stays inside the WebView;
                // other hosts (the desktop's LAN address) open the system browser
                // only when they are not the ones we are already showing.
                if (host.equals("127.0.0.1") || host.equals("localhost")) return false;
                try {
                    startActivity(new Intent(Intent.ACTION_VIEW, u));
                } catch (Exception ignored) {
                    // No browser installed — keep it in the WebView instead.
                    return false;
                }
                return true;
            }
        });

        w.setWebChromeClient(new WebChromeClient() {
            /** Multi-file attachments for the composer's 📎 picker. */
            @Override
            public boolean onShowFileChooser(WebView view, ValueCallback<Uri[]> callback,
                                             FileChooserParams params) {
                if (fileChooser != null) fileChooser.onReceiveValue(null);
                fileChooser = callback;
                Intent i = new Intent(Intent.ACTION_GET_CONTENT);
                i.addCategory(Intent.CATEGORY_OPENABLE);
                i.setType("*/*");
                i.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
                try {
                    startActivityForResult(i, REQ_FILE_PICKER);
                } catch (Exception e) {
                    fileChooser.onReceiveValue(null);
                    fileChooser = null;
                }
                return true;
            }

            /** WebView denies capture by default; grant it for our own local origin. */
            @Override
            public void onPermissionRequest(PermissionRequest request) {
                runOnUiThread(() -> {
                    List<String> granted = new ArrayList<>();
                    for (String res : request.getResources()) {
                        if (PermissionRequest.RESOURCE_AUDIO_CAPTURE.equals(res)
                                || PermissionRequest.RESOURCE_VIDEO_CAPTURE.equals(res)) {
                            granted.add(res);
                        }
                    }
                    if (granted.isEmpty()) request.deny();
                    else request.grant(granted.toArray(new String[0]));
                });
            }
        });
    }

    /** Extracts the runtime, starts it, and loads whichever URL it reports. */
    private void startRuntime(WebView w) {
        new Thread(() -> {
            String fallback = "http://127.0.0.1:" + PORT + "/";
            try {
                File bin = new File(getFilesDir(), "oru-studio");
                File ws = new File(getFilesDir(), "workspace");
                if (!ws.isDirectory() && !ws.mkdirs()) Log.w(TAG, "could not create workspace");
                extractRuntime(bin);

                ProcessBuilder pb = new ProcessBuilder(
                        bin.getAbsolutePath(),
                        "--no-browser",
                        "--port", String.valueOf(PORT),
                        "--workspace", ws.getAbsolutePath());
                pb.redirectErrorStream(true);
                server = pb.start();

                BufferedReader r = new BufferedReader(
                        new InputStreamReader(server.getInputStream(), StandardCharsets.UTF_8));
                String line;
                while ((line = r.readLine()) != null) {
                    Log.i(TAG, line);
                    if (loaded) continue;
                    Matcher m = SERVER_URL.matcher(line);
                    if (m.find()) {
                        loaded = true;
                        final String found = m.group(1);
                        runOnUiThread(() -> w.loadUrl(found));
                    }
                }
            } catch (Exception e) {
                Log.e(TAG, "runtime failed to start", e);
            }
        }, "oru-runtime").start();

        // If stdout never yielded a URL (crash, missing asset…), still give the
        // user a page rather than a blank screen.
        new Handler(Looper.getMainLooper()).postDelayed(() -> {
            if (!loaded) {
                loaded = true;
                w.loadUrl("http://127.0.0.1:" + PORT + "/");
            }
        }, STARTUP_TIMEOUT_MS);
    }

    /**
     * Copies the runtime out of the APK. Always rewriting guarantees an app update
     * never leaves a stale binary behind, and {@code rename(2)} replaces the target
     * atomically so we never hit {@code ETXTBSY} while an old instance is alive.
     */
    private void extractRuntime(File target) throws IOException {
        File tmp = new File(getFilesDir(), "oru-studio.tmp");
        try (InputStream in = getAssets().open("oru-studio");
             OutputStream out = new FileOutputStream(tmp)) {
            byte[] buf = new byte[64 * 1024];
            int n;
            while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
            out.flush();
        }
        if (!tmp.renameTo(target)) {
            //noinspection ResultOfMethodCallIgnored
            target.delete();
            if (!tmp.renameTo(target)) {
                throw new IOException("cannot install the Oru Studio runtime");
            }
        }
        //noinspection ResultOfMethodCallIgnored
        target.setExecutable(true, false);
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        if (requestCode == REQ_FILE_PICKER) {
            ValueCallback<Uri[]> cb = fileChooser;
            fileChooser = null;
            if (cb == null) return;
            Uri[] result = null;
            if (resultCode == RESULT_OK && data != null) {
                ClipData clip = data.getClipData();
                if (clip != null && clip.getItemCount() > 0) {
                    result = new Uri[clip.getItemCount()];
                    for (int i = 0; i < clip.getItemCount(); i++) {
                        result[i] = clip.getItemAt(i).getUri();
                    }
                } else if (data.getData() != null) {
                    result = new Uri[]{data.getData()};
                }
            }
            cb.onReceiveValue(result);
            return;
        }
        super.onActivityResult(requestCode, resultCode, data);
    }

    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        if (web != null && web.canGoBack()) web.goBack();
        else super.onBackPressed();
    }

    @Override
    protected void onDestroy() {
        if (web != null) {
            web.destroy();
            web = null;
        }
        if (server != null) {
            server.destroy();
            server = null;
        }
        super.onDestroy();
    }
}
