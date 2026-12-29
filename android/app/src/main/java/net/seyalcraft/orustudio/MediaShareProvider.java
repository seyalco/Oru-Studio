package net.seyalcraft.orustudio;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;

import java.io.File;
import java.io.FileNotFoundException;
import java.util.List;

/**
 * Dependency-free read-only {@link ContentProvider} that exposes local Oru Studio media files
 * ({@code <filesDir>/workspace/<bookSlug>/public/media/<filename>}) via {@code content://} URIs
 * so Android users can share voice memos, images, videos, and attachments directly into external
 * apps (such as TTS/STT/Whisper apps, Telegram, or Drive) via {@code Intent.ACTION_SEND}.
 */
public class MediaShareProvider extends ContentProvider {
    public static final String AUTHORITY = "net.seyalcraft.orustudio.media";

    public static Uri buildUri(String bookSlug, String filename) {
        return new Uri.Builder()
                .scheme("content")
                .authority(AUTHORITY)
                .appendPath(bookSlug)
                .appendPath(filename)
                .build();
    }

    @Override
    public boolean onCreate() {
        return true;
    }

    private File resolveMediaFile(Uri uri) throws FileNotFoundException {
        if (getContext() == null || uri == null) {
            throw new FileNotFoundException("Invalid media URI");
        }
        List<String> segs = uri.getPathSegments();
        if (segs == null || segs.size() != 2) {
            throw new FileNotFoundException("Expected /<bookSlug>/<filename>");
        }
        String slug = segs.get(0);
        String filename = segs.get(1);
        if (slug.isEmpty() || filename.isEmpty()
                || slug.contains("..") || slug.contains("/") || slug.contains("\\")
                || filename.contains("..") || filename.contains("/") || filename.contains("\\")) {
            throw new FileNotFoundException("Unsafe path segment");
        }
        File ws = new File(getContext().getFilesDir(), "workspace");
        File media = new File(new File(new File(ws, slug), "public/media"), filename);
        if (!media.isFile()) {
            throw new FileNotFoundException("Media file not found: " + filename);
        }
        return media;
    }

    @Override
    public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        if (mode == null || !mode.startsWith("r")) {
            throw new SecurityException("Oru Studio media provider is read-only");
        }
        File file = resolveMediaFile(uri);
        return ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override
    public String getType(Uri uri) {
        if (uri == null) return "application/octet-stream";
        String name = uri.getLastPathSegment();
        if (name == null) return "application/octet-stream";
        String low = name.toLowerCase();
        if (low.endsWith(".opus") || low.endsWith(".ogg") || low.endsWith(".oga")) return "audio/ogg";
        if (low.endsWith(".mp3")) return "audio/mpeg";
        if (low.endsWith(".m4a")) return "audio/mp4";
        if (low.endsWith(".wav")) return "audio/wav";
        if (low.endsWith(".webm")) return "audio/webm";
        if (low.endsWith(".mp4") || low.endsWith(".m4v")) return "video/mp4";
        if (low.endsWith(".png")) return "image/png";
        if (low.endsWith(".jpg") || low.endsWith(".jpeg")) return "image/jpeg";
        if (low.endsWith(".webp")) return "image/webp";
        if (low.endsWith(".gif")) return "image/gif";
        if (low.endsWith(".pdf")) return "application/pdf";
        return "application/octet-stream";
    }

    @Override
    public Cursor query(Uri uri, String[] projection, String selection, String[] selectionArgs, String sortOrder) {
        try {
            File file = resolveMediaFile(uri);
            String[] cols = (projection == null || projection.length == 0)
                    ? new String[]{OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE}
                    : projection;
            MatrixCursor cursor = new MatrixCursor(cols, 1);
            Object[] row = new Object[cols.length];
            for (int i = 0; i < cols.length; i++) {
                if (OpenableColumns.DISPLAY_NAME.equals(cols[i])) {
                    row[i] = file.getName();
                } else if (OpenableColumns.SIZE.equals(cols[i])) {
                    row[i] = file.length();
                }
            }
            cursor.addRow(row);
            return cursor;
        } catch (FileNotFoundException e) {
            return new MatrixCursor(new String[]{OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE}, 0);
        }
    }

    @Override
    public Uri insert(Uri uri, ContentValues values) {
        throw new UnsupportedOperationException("Read-only");
    }

    @Override
    public int delete(Uri uri, String selection, String[] selectionArgs) {
        throw new UnsupportedOperationException("Read-only");
    }

    @Override
    public int update(Uri uri, ContentValues values, String selection, String[] selectionArgs) {
        throw new UnsupportedOperationException("Read-only");
    }
}
