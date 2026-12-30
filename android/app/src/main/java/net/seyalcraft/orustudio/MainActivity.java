package net.seyalcraft.orustudio;

import android.Manifest;
import android.annotation.SuppressLint;
import android.app.Activity;
import android.content.ClipData;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.graphics.Color;
import android.graphics.Typeface;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.system.Os;
import android.util.Log;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.webkit.CookieManager;
import android.webkit.JavascriptInterface;
import android.webkit.PermissionRequest;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceError;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.TextView;

import java.io.File;
import java.io.FileInputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;

/**
 * Standalone Android shell for Oru Studio.
 *
 * <p>Loads the Rust runtime in-process via JNI ({@code liboru_studio.so} in {@code jniLibs/})
 * instead of executing a subprocess from {@code filesDir} — complying fully with Android 10+
 * SELinux W^X and Android 12+ Phantom Process Killer rules while sharing the exact same
 * codebase, {@code .oru} archive format, and incremental LAN sync protocol as desktop.
 */
public class MainActivity extends Activity {
    private static final String TAG = "OruStudio";
    private static final int PORT = 3365;
    private static final int REQ_PERMISSIONS = 41;
    private static final int REQ_FILE_PICKER = 42;
    private static final int BG_DARK = Color.parseColor("#0B0F19");
    private static final int FG_PRIMARY = Color.parseColor("#EDF2F7");
    private static final int FG_MUTED = Color.parseColor("#8B9BB4");
    private static final int BG_LIGHT = Color.parseColor("#F5F2EB");
    private static final int BAR_LIGHT = Color.parseColor("#EBE5D9");
    private static final int FG_LIGHT_PRIMARY = Color.parseColor("#18181B");
    private static final int FG_LIGHT_MUTED = Color.parseColor("#6B665D");
    private static final int ACCENT = Color.parseColor("#6366F1");
    private static final String PREFS_NAME = "oru_studio_prefs";
    private static final String PREF_THEME = "theme";

    private static volatile boolean nativeLoaded;
    private static volatile String nativeLoadError;

    static {
        try {
            System.loadLibrary("oru_studio");
            nativeLoaded = true;
        } catch (Throwable t) {
            nativeLoaded = false;
            nativeLoadError = t.getClass().getSimpleName() + ": " + t.getMessage();
            Log.e(TAG, "Failed to load liboru_studio.so", t);
        }
    }

    private static native int nativeStartServer(int preferredPort);

    private static native void nativeStopServer();

    private FrameLayout rootLayout;
    private WebView web;
    private LinearLayout splashOverlay;
    private ProgressBar splashSpinner;
    private TextView splashStatus;
    private Button retryButton;

    private ValueCallback<Uri[]> fileChooser;
    private volatile String activeUrl;
    private volatile boolean pageReady;
    private volatile String pendingDeepLink;
    private volatile boolean immersiveFullscreen;
    private volatile boolean lightThemeActive;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        captureDeepLinkIntent(getIntent());
        lightThemeActive = resolveInitialLightTheme();
        requestNeededPermissions();

        int bg = lightThemeActive ? BG_LIGHT : BG_DARK;
        rootLayout = new FrameLayout(this);
        rootLayout.setBackgroundColor(bg);

        web = new WebView(this);
        web.setBackgroundColor(bg);
        rootLayout.addView(web, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT));

        splashOverlay = buildSplashOverlay();
        rootLayout.addView(splashOverlay, new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT));

        setContentView(rootLayout);
        installFullscreenRevealListener();
        // Configure system bar colors & light/dark icon contrast ONLY after setContentView()
        // so PhoneWindow's DecorView & WindowInsetsController are safely initialized on Android 11+.
        rootLayout.post(() -> configureSystemBars(lightThemeActive));
        configureWebView(web);
        bootEmbeddedRuntime();
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        captureDeepLinkIntent(intent);
        flushPendingDeepLink();
    }

    private void captureDeepLinkIntent(Intent intent) {
        if (intent == null) return;
        Uri data = intent.getData();
        if (data != null && "oru".equalsIgnoreCase(data.getScheme())) {
            pendingDeepLink = data.toString();
        }
    }

    private void flushPendingDeepLink() {
        final String link = pendingDeepLink;
        if (link == null || !pageReady || web == null) return;
        pendingDeepLink = null;
        final String jsArg = org.json.JSONObject.quote(link);
        runOnUiThread(() -> {
            if (web != null) {
                web.evaluateJavascript(
                        "(function(){try{if(window.__oruHandleDeepLink)window.__oruHandleDeepLink(" + jsArg + ");}catch(e){console.error(e);}})()",
                        null);
            }
        });
    }

    private boolean resolveInitialLightTheme() {
        try {
            SharedPreferences prefs = getSharedPreferences(PREFS_NAME, MODE_PRIVATE);
            String saved = prefs.getString(PREF_THEME, null);
            if ("light".equals(saved)) return true;
            if ("dark".equals(saved)) return false;
            int nightMask = getResources().getConfiguration().uiMode & Configuration.UI_MODE_NIGHT_MASK;
            return nightMask != Configuration.UI_MODE_NIGHT_YES;
        } catch (Throwable t) {
            Log.w(TAG, "Failed to resolve initial theme; defaulting to dark", t);
            return false;
        }
    }

    private void notifyWebRevealFullscreenExit() {
        if (!immersiveFullscreen || !pageReady || web == null) return;
        runOnUiThread(() -> {
            if (web != null) {
                web.evaluateJavascript(
                        "(function(){try{if(window.__oruRevealFullscreenExit)window.__oruRevealFullscreenExit();}catch(e){}})()",
                        null);
            }
        });
    }

    @SuppressWarnings("deprecation")
    private void installFullscreenRevealListener() {
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && rootLayout != null) {
                rootLayout.setOnApplyWindowInsetsListener((v, insets) -> {
                    if (immersiveFullscreen && insets.isVisible(WindowInsets.Type.statusBars())) {
                        notifyWebRevealFullscreenExit();
                    }
                    return v.onApplyWindowInsets(insets);
                });
            } else {
                Window window = getWindow();
                if (window != null) {
                    window.getDecorView().setOnSystemUiVisibilityChangeListener(visibility -> {
                        if (immersiveFullscreen && (visibility & View.SYSTEM_UI_FLAG_FULLSCREEN) == 0) {
                            notifyWebRevealFullscreenExit();
                        }
                    });
                }
            }
        } catch (Throwable t) {
            Log.w(TAG, "Could not attach fullscreen reveal listener", t);
        }
    }

    @SuppressWarnings("deprecation")
    private void configureSystemBars(boolean isLight) {
        lightThemeActive = isLight;
        try {
            Window window = getWindow();
            if (window == null) return;
            window.addFlags(WindowManager.LayoutParams.FLAG_DRAWS_SYSTEM_BAR_BACKGROUNDS);
            int barColor = isLight ? BAR_LIGHT : BG_DARK;
            window.setStatusBarColor(barColor);
            window.setNavigationBarColor(barColor);
            if (rootLayout != null) rootLayout.setBackgroundColor(isLight ? BG_LIGHT : BG_DARK);
            if (web != null) web.setBackgroundColor(isLight ? BG_LIGHT : BG_DARK);

            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                WindowInsetsController ctrl = window.getInsetsController();
                if (ctrl != null) {
                    int mask = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                            | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
                    ctrl.setSystemBarsAppearance(isLight ? mask : 0, mask);
                }
            } else if (!immersiveFullscreen) {
                View decor = window.getDecorView();
                int flags = 0;
                if (isLight) {
                    flags |= View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR;
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                        flags |= View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
                    }
                }
                decor.setSystemUiVisibility(flags);
            }
        } catch (Throwable t) {
            Log.w(TAG, "Failed to update system bar appearance", t);
        }
    }

    @SuppressWarnings("deprecation")
    private void applyImmersiveFullscreen(boolean enabled) {
        immersiveFullscreen = enabled;
        try {
            Window window = getWindow();
            if (window == null) return;
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                WindowManager.LayoutParams lp = window.getAttributes();
                lp.layoutInDisplayCutoutMode = enabled
                        ? WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
                        : WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_DEFAULT;
                window.setAttributes(lp);
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                WindowInsetsController ctrl = window.getInsetsController();
                if (ctrl != null) {
                    if (enabled) {
                        ctrl.setSystemBarsBehavior(
                                WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
                        ctrl.hide(WindowInsets.Type.statusBars() | WindowInsets.Type.navigationBars());
                    } else {
                        ctrl.show(WindowInsets.Type.statusBars() | WindowInsets.Type.navigationBars());
                    }
                }
            } else {
                View decor = window.getDecorView();
                if (enabled) {
                    decor.setSystemUiVisibility(
                            View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                                    | View.SYSTEM_UI_FLAG_FULLSCREEN
                                    | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                                    | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                                    | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                                    | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
                } else {
                    configureSystemBars(lightThemeActive);
                }
            }
        } catch (Throwable t) {
            Log.w(TAG, "Failed to toggle immersive fullscreen", t);
        }
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus && immersiveFullscreen) {
            applyImmersiveFullscreen(true);
        }
    }

    private LinearLayout buildSplashOverlay() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setGravity(Gravity.CENTER);
        box.setBackgroundColor(lightThemeActive ? BG_LIGHT : BG_DARK);
        int pad = dp(32);
        box.setPadding(pad, pad, pad, pad);

        ImageView icon = new ImageView(this);
        icon.setImageResource(R.mipmap.ic_launcher);
        LinearLayout.LayoutParams iconLp = new LinearLayout.LayoutParams(dp(72), dp(72));
        iconLp.bottomMargin = dp(16);
        box.addView(icon, iconLp);

        TextView title = new TextView(this);
        title.setText(R.string.app_name);
        title.setTextColor(lightThemeActive ? FG_LIGHT_PRIMARY : FG_PRIMARY);
        title.setTextSize(TypedValue.COMPLEX_UNIT_SP, 22);
        title.setTypeface(Typeface.DEFAULT_BOLD);
        title.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams titleLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT);
        titleLp.bottomMargin = dp(10);
        box.addView(title, titleLp);

        splashSpinner = new ProgressBar(this);
        LinearLayout.LayoutParams spinLp = new LinearLayout.LayoutParams(dp(32), dp(32));
        spinLp.bottomMargin = dp(12);
        box.addView(splashSpinner, spinLp);

        splashStatus = new TextView(this);
        splashStatus.setText("Starting your offline notebook…");
        splashStatus.setTextColor(lightThemeActive ? FG_LIGHT_MUTED : FG_MUTED);
        splashStatus.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14);
        splashStatus.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams statusLp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT);
        statusLp.bottomMargin = dp(18);
        box.addView(splashStatus, statusLp);

        retryButton = new Button(this);
        retryButton.setText("Retry");
        retryButton.setAllCaps(false);
        retryButton.setTextColor(Color.WHITE);
        retryButton.setBackgroundColor(ACCENT);
        retryButton.setPadding(dp(24), dp(10), dp(24), dp(10));
        retryButton.setVisibility(View.GONE);
        retryButton.setOnClickListener(v -> bootEmbeddedRuntime());
        box.addView(retryButton, new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                LinearLayout.LayoutParams.WRAP_CONTENT));

        return box;
    }

    private int dp(int value) {
        return Math.round(TypedValue.applyDimension(
                TypedValue.COMPLEX_UNIT_DIP, value, getResources().getDisplayMetrics()));
    }

    private void showLoadingState(String message) {
        runOnUiThread(() -> {
            if (splashOverlay == null) return;
            splashOverlay.setVisibility(View.VISIBLE);
            splashOverlay.setAlpha(1f);
            splashSpinner.setVisibility(View.VISIBLE);
            retryButton.setVisibility(View.GONE);
            splashStatus.setText(message);
        });
    }

    private void showErrorState(String message) {
        runOnUiThread(() -> {
            if (splashOverlay == null) return;
            splashOverlay.setVisibility(View.VISIBLE);
            splashOverlay.setAlpha(1f);
            splashSpinner.setVisibility(View.GONE);
            retryButton.setVisibility(View.VISIBLE);
            splashStatus.setText(message);
        });
    }

    private void hideSplash() {
        runOnUiThread(() -> {
            if (splashOverlay == null || splashOverlay.getVisibility() != View.VISIBLE) return;
            splashOverlay.animate()
                    .alpha(0f)
                    .setDuration(180)
                    .withEndAction(() -> {
                        if (splashOverlay != null) splashOverlay.setVisibility(View.GONE);
                    })
                    .start();
        });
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

    @SuppressLint({"SetJavaScriptEnabled", "AddJavascriptInterface"})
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

        CookieManager.getInstance().setAcceptCookie(true);
        CookieManager.getInstance().setAcceptThirdPartyCookies(w, true);

        w.addJavascriptInterface(new AndroidBridge(), "OruAndroid");

        w.setWebViewClient(new WebViewClient() {
            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest req) {
                Uri u = req.getUrl();
                String scheme = u.getScheme() == null ? "" : u.getScheme();
                if (!"http".equals(scheme) && !"https".equals(scheme)) return false;
                String host = u.getHost() == null ? "" : u.getHost();
                if (host.equals("127.0.0.1") || host.equals("localhost")) return false;
                try {
                    startActivity(new Intent(Intent.ACTION_VIEW, u));
                } catch (Exception ignored) {
                    return false;
                }
                return true;
            }

            @Override
            public void onPageFinished(WebView view, String url) {
                super.onPageFinished(view, url);
                if (url != null && (url.startsWith("http://127.0.0.1:") || url.startsWith("http://localhost:"))) {
                    pageReady = true;
                    hideSplash();
                    flushPendingDeepLink();
                }
            }

            @Override
            public void onReceivedError(WebView view, WebResourceRequest req, WebResourceError err) {
                super.onReceivedError(view, req, err);
                if (req != null && req.isForMainFrame()) {
                    String desc = err != null && err.getDescription() != null
                            ? err.getDescription().toString()
                            : "Unable to connect to embedded runtime";
                    Log.e(TAG, "Main-frame WebView error: " + desc);
                    showErrorState("Could not open Oru Studio workspace.\n" + desc);
                }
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

    /** Starts the in-process Rust runtime over JNI and loads it in the WebView. */
    private void bootEmbeddedRuntime() {
        pageReady = false;
        showLoadingState("Starting your offline notebook…");

        if (!nativeLoaded) {
            showErrorState("Native Oru Studio engine is unavailable on this device.\n"
                    + (nativeLoadError != null ? nativeLoadError : "liboru_studio.so not found"));
            return;
        }

        new Thread(() -> {
            try {
                File ws = new File(getFilesDir(), "workspace");
                if (!ws.isDirectory() && !ws.mkdirs()) {
                    throw new IllegalStateException("Could not create workspace directory: " + ws);
                }
                File errLog = new File(getCacheDir(), "startup-error.log");
                if (errLog.exists()) {
                    //noinspection ResultOfMethodCallIgnored
                    errLog.delete();
                }

                File tmpDir = new File(getCacheDir(), "tmp");
                if (!tmpDir.isDirectory() && !tmpDir.mkdirs()) {
                    throw new IllegalStateException("Could not create temp directory: " + tmpDir);
                }

                Os.setenv("ORU_WORKSPACE_DIR", ws.getAbsolutePath(), true);
                Os.setenv("ORU_ERROR_LOG", errLog.getAbsolutePath(), true);
                Os.setenv("TMPDIR", tmpDir.getAbsolutePath(), true);
                Os.setenv("TEMP", tmpDir.getAbsolutePath(), true);
                Os.setenv("TMP", tmpDir.getAbsolutePath(), true);

                int boundPort = nativeStartServer(PORT);
                if (boundPort <= 0) {
                    String detail = readTextFile(errLog);
                    if (detail.isEmpty()) detail = "nativeStartServer returned " + boundPort;
                    showErrorState("Oru Studio could not start its local engine.\n" + detail);
                    return;
                }

                final String url = "http://127.0.0.1:" + boundPort + "/";
                activeUrl = url;
                Log.i(TAG, "In-process Oru Studio ready at " + url);
                runOnUiThread(() -> {
                    if (web != null) web.loadUrl(url);
                });
            } catch (Throwable t) {
                Log.e(TAG, "Failed to start embedded runtime", t);
                showErrorState("Startup failed:\n" + t.getMessage());
            }
        }, "oru-runtime-boot").start();
    }

    private static String readTextFile(File f) {
        if (f == null || !f.isFile()) return "";
        try (FileInputStream in = new FileInputStream(f)) {
            byte[] buf = new byte[4096];
            int n = in.read(buf);
            if (n <= 0) return "";
            return new String(buf, 0, n, StandardCharsets.UTF_8).trim();
        } catch (Exception ignored) {
            return "";
        }
    }

    private final class AndroidBridge {
        @JavascriptInterface
        public boolean isAndroid() {
            return true;
        }

        @JavascriptInterface
        public void setFullscreen(boolean enabled) {
            runOnUiThread(() -> applyImmersiveFullscreen(enabled));
        }

        @JavascriptInterface
        public void setTheme(String theme) {
            final boolean isLight = "light".equalsIgnoreCase(theme);
            getSharedPreferences(PREFS_NAME, MODE_PRIVATE)
                    .edit()
                    .putString(PREF_THEME, isLight ? "light" : "dark")
                    .apply();
            runOnUiThread(() -> configureSystemBars(isLight));
        }

        @JavascriptInterface
        public boolean shareMediaFile(String bookSlug, String filename, String mime) {
            if (bookSlug == null || filename == null || bookSlug.trim().isEmpty() || filename.trim().isEmpty()) {
                return false;
            }
            final String cleanSlug = bookSlug.trim();
            final String cleanFile = filename.trim();
            final String safeMime = (mime != null && !mime.trim().isEmpty()) ? mime.trim() : "*/*";
            runOnUiThread(() -> {
                try {
                    Uri uri = MediaShareProvider.buildUri(cleanSlug, cleanFile);
                    Intent send = new Intent(Intent.ACTION_SEND);
                    send.setType(safeMime);
                    send.putExtra(Intent.EXTRA_STREAM, uri);
                    send.putExtra(Intent.EXTRA_TITLE, cleanFile);
                    send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                    startActivity(Intent.createChooser(send, "Share " + cleanFile));
                } catch (Exception e) {
                    Log.e(TAG, "Failed to share media file", e);
                }
            });
            return true;
        }

        @JavascriptInterface
        public void closeApp() {
            runOnUiThread(() -> {
                if (nativeLoaded) {
                    new Thread(MainActivity::nativeStopServer, "oru-runtime-stop").start();
                }
                finishAndRemoveTask();
            });
        }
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
        if (web != null && pageReady) {
            web.evaluateJavascript(
                    "(function(){try{return window.__oruHandleAndroidBack?window.__oruHandleAndroidBack():'exit';}catch(e){return 'exit';}})()",
                    value -> {
                        if ("\"handled\"".equals(value)) return;
                        if (web != null && web.canGoBack()) web.goBack();
                        else MainActivity.super.onBackPressed();
                    });
            return;
        }
        super.onBackPressed();
    }

    @Override
    protected void onDestroy() {
        if (web != null) {
            web.destroy();
            web = null;
        }
        if (isFinishing() && nativeLoaded) {
            nativeStopServer();
        }
        super.onDestroy();
    }
}
