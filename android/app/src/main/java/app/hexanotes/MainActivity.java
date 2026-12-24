package app.hexanotes;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.graphics.Color;
import android.graphics.Insets;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.util.AtomicFile;
import android.util.Base64;
import android.view.View;
import android.view.WindowInsets;
import android.webkit.JavascriptInterface;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import android.widget.Toast;
import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.util.Map;

/** Shows the web version of HexaNotes and gives it storage and file dialogs. */
public class MainActivity extends Activity {
    /** Reserved for apps by Android, so it can't clash with a real site. */
    private static final String HOST = "appassets.androidplatform.net";
    private static final int PICK = 1;
    private static final int SAVE = 2;

    private FrameLayout root;
    private WebView web;
    private ValueCallback<Uri[]> picked;
    private byte[] toSave;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        root = new FrameLayout(this);
        root.setBackgroundColor(getColor(R.color.page));
        root.setOnApplyWindowInsetsListener(this::makeRoom);
        setContentView(root);
        boolean debuggable = (getApplicationInfo().flags & ApplicationInfo.FLAG_DEBUGGABLE) != 0;
        WebView.setWebContentsDebuggingEnabled(debuggable);
        showApp();
    }

    private void showApp() {
        web = new WebView(this);
        web.setBackgroundColor(Color.TRANSPARENT);
        web.getSettings().setJavaScriptEnabled(true);
        web.getSettings().setAllowFileAccess(false);
        web.getSettings().setAllowContentAccess(false);
        // The app has its own text size setting, and lays itself out.
        web.getSettings().setTextZoom(100);
        web.addJavascriptInterface(new Bridge(), "HexaAndroid");
        web.setWebViewClient(new Pages());
        web.setWebChromeClient(new Dialogs());
        root.addView(web);
        web.loadUrl("https://" + HOST + "/index.html");
    }

    /** Keeps the app clear of the system bars and the on-screen keyboard. */
    private WindowInsets makeRoom(View view, WindowInsets insets) {
        if (Build.VERSION.SDK_INT >= 30) {
            Insets i = insets.getInsets(
                    WindowInsets.Type.systemBars()
                            | WindowInsets.Type.displayCutout()
                            | WindowInsets.Type.ime());
            view.setPadding(i.left, i.top, i.right, i.bottom);
            return WindowInsets.CONSUMED;
        }
        view.setPadding(
                insets.getSystemWindowInsetLeft(),
                insets.getSystemWindowInsetTop(),
                insets.getSystemWindowInsetRight(),
                insets.getSystemWindowInsetBottom());
        return insets.consumeSystemWindowInsets();
    }

    @Override
    protected void onPause() {
        web.evaluateJavascript("globalThis.hexaFlush?.()", null);
        super.onPause();
    }

    @Override
    protected void onDestroy() {
        web.destroy();
        super.onDestroy();
    }

    @Override
    @SuppressWarnings("deprecation") // The replacement needs Android 13.
    public void onBackPressed() {
        web.evaluateJavascript("globalThis.hexaBack?.() ?? false", handled -> {
            if (!"true".equals(handled)) moveTaskToBack(true);
        });
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        if (request == PICK && picked != null) {
            Uri[] files = null;
            if (result == RESULT_OK && data != null) {
                if (data.getClipData() != null) {
                    files = new Uri[data.getClipData().getItemCount()];
                    for (int i = 0; i < files.length; i++) {
                        files[i] = data.getClipData().getItemAt(i).getUri();
                    }
                } else if (data.getData() != null) {
                    files = new Uri[] {data.getData()};
                }
            }
            picked.onReceiveValue(files);
            picked = null;
        } else if (request == SAVE) {
            byte[] bytes = toSave;
            toSave = null;
            if (result != RESULT_OK || data == null || data.getData() == null) return;
            if (bytes == null) {
                say("The export was interrupted. Please try again.");
                return;
            }
            try (OutputStream out = getContentResolver().openOutputStream(data.getData(), "wt")) {
                out.write(bytes);
                say("Exported");
            } catch (Exception e) {
                say("Export failed: " + e.getMessage());
            }
        }
    }

    private void say(String text) {
        Toast.makeText(this, text, Toast.LENGTH_LONG).show();
    }

    private void open(Intent intent, int request) {
        try {
            startActivityForResult(intent, request);
        } catch (ActivityNotFoundException e) {
            say("There is no app on this device that can do this.");
            if (picked != null) picked.onReceiveValue(null);
            picked = null;
        }
    }

    /** Serves the app's own files, and sends every other address to the browser. */
    private class Pages extends WebViewClient {
        @Override
        public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
            Uri url = request.getUrl();
            if (HOST.equals(url.getHost()) && url.getPath() != null) {
                try {
                    String path = url.getPath().substring(1);
                    return new WebResourceResponse(type(path), null, getAssets().open(path));
                } catch (IOException e) {
                    // Falls through to "not found".
                }
            }
            return new WebResourceResponse("text/plain", "utf-8", 404, "Not found", Map.of(),
                    new ByteArrayInputStream(new byte[0]));
        }

        private String type(String path) {
            if (path.endsWith(".html")) return "text/html";
            if (path.endsWith(".js")) return "text/javascript";
            if (path.endsWith(".wasm")) return "application/wasm";
            if (path.endsWith(".png")) return "image/png";
            return "application/octet-stream";
        }

        @Override
        public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
            Uri url = request.getUrl();
            if (HOST.equals(url.getHost())) return false;
            String scheme = url.getScheme();
            if ("https".equals(scheme) || "http".equals(scheme) || "mailto".equals(scheme)) {
                try {
                    startActivity(new Intent(Intent.ACTION_VIEW, url));
                } catch (ActivityNotFoundException e) {
                    say("There is no app on this device that can open this link.");
                }
            }
            return true;
        }

        @Override
        public boolean onRenderProcessGone(WebView view, RenderProcessGoneDetail detail) {
            // Android reclaimed the memory. Everything is saved, so just start again.
            root.removeView(view);
            view.destroy();
            showApp();
            return true;
        }
    }

    private class Dialogs extends WebChromeClient {
        @Override
        public boolean onShowFileChooser(
                WebView view, ValueCallback<Uri[]> callback, FileChooserParams params) {
            if (picked != null) picked.onReceiveValue(null);
            picked = callback;
            String[] accept = params.getAcceptTypes();
            boolean images = accept.length > 0 && accept[0].startsWith("image/");
            // Many file managers don't know Markdown, so notes can be picked from all files.
            open(new Intent(Intent.ACTION_GET_CONTENT)
                    .addCategory(Intent.CATEGORY_OPENABLE)
                    .setType(images ? "image/*" : "*/*")
                    .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true), PICK);
            return true;
        }
    }

    /** What the page can call, see web/host.js. Runs on a thread of its own. */
    private class Bridge {
        private AtomicFile file(String name) throws IOException {
            File data = new File(getFilesDir(), "data").getCanonicalFile();
            File file = new File(data, name).getCanonicalFile();
            if (!file.getPath().startsWith(data.getPath() + File.separator)) {
                throw new IOException("bad file name");
            }
            file.getParentFile().mkdirs();
            return new AtomicFile(file);
        }

        /** Returns null if there is no such file. */
        @JavascriptInterface
        public String read(String name) throws IOException {
            try {
                return Base64.encodeToString(file(name).readFully(), Base64.NO_WRAP);
            } catch (FileNotFoundException e) {
                return null;
            }
        }

        /** Replaces a file in one step. Returns what went wrong, if anything. */
        @JavascriptInterface
        public String write(String name, String base64) {
            try {
                AtomicFile file = file(name);
                FileOutputStream out = file.startWrite();
                try {
                    out.write(Base64.decode(base64, Base64.DEFAULT));
                    file.finishWrite(out);
                } catch (IOException e) {
                    file.failWrite(out);
                    throw e;
                }
                return null;
            } catch (IOException e) {
                return String.valueOf(e.getMessage());
            }
        }

        @JavascriptInterface
        public void saveAs(String name, String type, String base64) {
            byte[] bytes = Base64.decode(base64, Base64.DEFAULT);
            runOnUiThread(() -> {
                toSave = bytes;
                open(new Intent(Intent.ACTION_CREATE_DOCUMENT)
                        .addCategory(Intent.CATEGORY_OPENABLE)
                        .setType(type)
                        .putExtra(Intent.EXTRA_TITLE, name), SAVE);
            });
        }

        /** Matches the area around the system bars to the app's theme. */
        @JavascriptInterface
        @SuppressWarnings("deprecation")
        public void setBars(String color, boolean dark) {
            String[] rgb = color.replaceAll("[^0-9,]", "").split(",");
            int page = Color.rgb(
                    Integer.parseInt(rgb[0]), Integer.parseInt(rgb[1]), Integer.parseInt(rgb[2]));
            runOnUiThread(() -> {
                root.setBackgroundColor(page);
                getWindow().setStatusBarColor(page);
                getWindow().setNavigationBarColor(page);
                int light = View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR
                        | View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
                root.setSystemUiVisibility(dark ? 0 : light);
            });
        }
    }
}
