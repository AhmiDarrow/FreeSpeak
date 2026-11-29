package app.freespeak.FreeSpeak;

import android.app.Activity;
import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import androidx.core.content.FileProvider;
import android.os.SystemClock;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.SocketTimeoutException;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import javax.net.ssl.HttpsURLConnection;

/** Download updates and launch the system installer for a verified APK. */
public class UpdateInstaller {
    public static void install(Activity activity, String path) {
        File apk = new File(path);
        Intent intent = new Intent(Intent.ACTION_VIEW);
        intent.setFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        if (Build.VERSION.SDK_INT >= 24) {
            Uri uri = FileProvider.getUriForFile(
                activity, "app.freespeak.FreeSpeak.fileprovider", apk);
            intent.setDataAndType(uri, "application/vnd.android.package-archive");
        } else {
            intent.setDataAndType(Uri.fromFile(apk), "application/vnd.android.package-archive");
        }
        activity.startActivity(intent);
    }

    /** Fetch update data with the system TLS verifier. Package downloads stream to private storage. */
    public static byte[] fetch(String method, String address, String userAgent, String[] headers,
                               long limit, String destination, int timeoutSeconds) throws IOException {
        URL url = new URL(address);
        long deadline = SystemClock.elapsedRealtime() + timeoutSeconds * 1000L;
        boolean sendHeaders = true;
        for (int hop = 0; hop <= 5; hop++) {
            if (!"https".equals(url.getProtocol())) {
                throw new IOException("update requests and redirects require HTTPS");
            }
            HttpsURLConnection connection = (HttpsURLConnection) url.openConnection();
            try {
                connection.setRequestMethod(method);
                connection.setInstanceFollowRedirects(false);
                connection.setConnectTimeout(Math.min(10000, timeLeft(deadline)));
                connection.setReadTimeout(Math.min(30000, timeLeft(deadline)));
                connection.setRequestProperty("User-Agent", userAgent);
                if (sendHeaders) {
                    for (String header : headers) {
                        int split = header.indexOf(':');
                        connection.setRequestProperty(header.substring(0, split), header.substring(split + 1).trim());
                    }
                }
                int status = connection.getResponseCode();
                if (status == 301 || status == 302 || status == 303 || status == 307 || status == 308) {
                    String location = connection.getHeaderField("Location");
                    if (location == null || hop == 5) {
                        throw new IOException("invalid update redirect");
                    }
                    URL next = new URL(url, location);
                    sendHeaders = sendHeaders && url.getProtocol().equals(next.getProtocol())
                            && url.getHost().equalsIgnoreCase(next.getHost())
                            && port(url) == port(next);
                    url = next;
                    continue;
                }
                if (status < 200 || status >= 300) {
                    throw new IOException("update server returned HTTP " + status);
                }
                long size = connection.getContentLengthLong();
                if ("HEAD".equals(method)) {
                    return size < 0 ? new byte[0] : Long.toString(size).getBytes(StandardCharsets.US_ASCII);
                }
                if (size > limit) {
                    throw new IOException("update download exceeds " + limit + " bytes");
                }
                try (InputStream input = connection.getInputStream()) {
                    if (destination == null) {
                        ByteArrayOutputStream output = new ByteArrayOutputStream();
                        copy(input, output, limit, deadline);
                        return output.toByteArray();
                    }
                    try (OutputStream output = new FileOutputStream(destination)) {
                        copy(input, output, limit, deadline);
                    }
                    return new byte[0];
                }
            } finally {
                connection.disconnect();
            }
        }
        throw new IOException("too many update redirects");
    }

    private static int port(URL url) {
        return url.getPort() == -1 ? url.getDefaultPort() : url.getPort();
    }

    private static int timeLeft(long deadline) throws SocketTimeoutException {
        long remaining = deadline - SystemClock.elapsedRealtime();
        if (remaining <= 0) {
            throw new SocketTimeoutException("update request timed out");
        }
        return (int) remaining;
    }

    private static void copy(InputStream input, OutputStream output, long limit, long deadline) throws IOException {
        byte[] buffer = new byte[64 * 1024];
        long total = 0;
        int count;
        while ((count = input.read(buffer)) != -1) {
            timeLeft(deadline);
            total += count;
            if (total > limit) {
                throw new IOException("update download exceeds " + limit + " bytes");
            }
            output.write(buffer, 0, count);
        }
    }
}
