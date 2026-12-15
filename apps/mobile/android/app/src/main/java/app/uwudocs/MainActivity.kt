package app.uwudocs

import android.annotation.SuppressLint
import android.app.NativeActivity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.IntentSender
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Process
import android.provider.OpenableColumns
import android.window.OnBackInvokedDispatcher
import androidx.core.content.FileProvider
import com.google.android.gms.common.ConnectionResult
import com.google.android.gms.common.GoogleApiAvailability
import com.google.mlkit.vision.documentscanner.GmsDocumentScannerOptions
import com.google.mlkit.vision.documentscanner.GmsDocumentScanning
import com.google.mlkit.vision.documentscanner.GmsDocumentScanningResult
import java.io.ByteArrayOutputStream
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * The window: Android's NativeActivity, in which the Rust library (`android_main` in
 * apps/mobile/src/lib.rs) runs the Slint interface. Rust calls the public methods below through
 * JNI; what comes back from the scanner and the picker goes to [UwuNative.finished].
 */
class MainActivity : NativeActivity() {
    companion object {
        private const val REQUEST_SCAN = 1
        private const val REQUEST_PICK = 2

        /** More than any scan or document UwUDocs takes; keeps a wrong pick from filling the memory. */
        private const val MAX_BYTES = 100L * 1024 * 1024
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Ahead of Slint's own callback, which would only finish() the window.
        if (Build.VERSION.SDK_INT >= 33) {
            onBackInvokedDispatcher.registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_OVERLAY) {
                UwuNative.back()
            }
        }
    }

    /** Back before Android 13 (from 13 on: the callback in onCreate). */
    @Deprecated("OnBackInvokedDispatcher from Android 13 on")
    @SuppressLint("MissingSuperCall")
    override fun onBackPressed() {
        UwuNative.back()
    }

    /** Slint's backend answers a Back nothing took with finish(): to the background instead. */
    override fun finish() {
        moveTaskToBack(true)
    }

    override fun onDestroy() {
        super.onDestroy()
        // Slint sets up its platform once per process, and a new window in the same process would
        // start a second android_main; so the process ends with its window.
        if (!isChangingConfigurations) Process.killProcess(Process.myPid())
    }

    /** From Rust when Back wasn't taken by the interface. */
    fun toBackground() {
        runOnUiThread { moveTaskToBack(true) }
    }

    /** Whether ML Kit's document scanner can run: it comes with Google Play services. */
    fun scanAvailable(): Boolean =
        GoogleApiAvailability.getInstance().isGooglePlayServicesAvailable(this) == ConnectionResult.SUCCESS

    /** ML Kit's document camera; the result arrives in [onActivityResult] as one PDF. */
    fun scan() {
        val options = GmsDocumentScannerOptions.Builder()
            .setScannerMode(GmsDocumentScannerOptions.SCANNER_MODE_FULL)
            .setGalleryImportAllowed(true)
            .setResultFormats(GmsDocumentScannerOptions.RESULT_FORMAT_PDF)
            .build()
        runOnUiThread {
            GmsDocumentScanning.getClient(options).getStartScanIntent(this)
                .addOnSuccessListener { sender ->
                    try {
                        startIntentSenderForResult(sender, REQUEST_SCAN, null, 0, 0, 0)
                    } catch (error: IntentSender.SendIntentException) {
                        failed("Der Scanner startet nicht: ${error.message}")
                    }
                }
                .addOnFailureListener { error -> failed("Der Scanner startet nicht: ${error.message}") }
        }
    }

    /** The system's file picker for PDFs and pictures. */
    fun pickFile() {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT)
            .addCategory(Intent.CATEGORY_OPENABLE)
            .setType("*/*")
            .putExtra(Intent.EXTRA_MIME_TYPES, arrayOf("application/pdf", "image/*"))
        runOnUiThread {
            try {
                startActivityForResult(intent, REQUEST_PICK)
            } catch (error: ActivityNotFoundException) {
                failed("Auf diesem Handy gibt es keine Dateiauswahl.")
            }
        }
    }

    /** Shows a file from the cache folder in another app; the error text, or null. */
    fun openFile(path: String, contentType: String): String? {
        val uri = try {
            FileProvider.getUriForFile(this, "$packageName.fileprovider", File(path))
        } catch (error: IllegalArgumentException) {
            return "Die Datei liegt nicht im Zwischenspeicher der App."
        }
        val intent = Intent(Intent.ACTION_VIEW)
            .setDataAndType(uri, contentType)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
        return try {
            startActivity(intent)
            null
        } catch (error: ActivityNotFoundException) {
            if (contentType == "application/pdf") {
                "Keine App zum Anzeigen von PDF-Dateien gefunden. Installiere zum Beispiel einen PDF-Betrachter."
            } else {
                "Keine App zum Anzeigen dieser Datei gefunden."
            }
        }
    }

    @Deprecated("NativeActivity has no ActivityResult API")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (requestCode != REQUEST_SCAN && requestCode != REQUEST_PICK) {
            @Suppress("DEPRECATION")
            super.onActivityResult(requestCode, resultCode, data)
            return
        }
        if (resultCode != RESULT_OK) {
            UwuNative.finished(null, null, null, null)
            return
        }
        if (requestCode == REQUEST_SCAN) {
            val uri = GmsDocumentScanningResult.fromActivityResultIntent(data)?.pdf?.uri
                ?: return failed("Der Scanner hat kein PDF geliefert.")
            val stamp = SimpleDateFormat("yyyy-MM-dd HH.mm", Locale.ROOT).format(Date())
            deliver(uri, "Scan $stamp.pdf", "application/pdf")
        } else {
            val uri = data?.data ?: return failed("Die Auswahl hat keine Datei geliefert.")
            deliver(uri, displayName(uri) ?: "Dokument", contentResolver.getType(uri) ?: "application/octet-stream")
        }
    }

    /** Reads the file off the main thread and hands it to Rust. */
    private fun deliver(uri: Uri, name: String, contentType: String) {
        Thread {
            val bytes = try {
                read(uri)
            } catch (error: Exception) {
                return@Thread failed("Die Datei lässt sich nicht lesen: ${error.message}")
            }
            if (bytes == null) {
                failed("Die Datei ist größer als 100 MB.")
            } else {
                UwuNative.finished(name, contentType, bytes, null)
            }
        }.start()
    }

    /** The bytes, or null past [MAX_BYTES]. */
    private fun read(uri: Uri): ByteArray? {
        val input = contentResolver.openInputStream(uri) ?: throw IllegalStateException("kein Inhalt")
        input.use {
            val out = ByteArrayOutputStream()
            val buffer = ByteArray(64 * 1024)
            while (true) {
                val count = it.read(buffer)
                if (count < 0) break
                out.write(buffer, 0, count)
                if (out.size() > MAX_BYTES) return null
            }
            return out.toByteArray()
        }
    }

    private fun displayName(uri: Uri): String? =
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
            if (cursor.moveToFirst() && !cursor.isNull(0)) cursor.getString(0) else null
        }

    private fun failed(message: String) {
        UwuNative.finished(null, null, null, message)
    }
}
