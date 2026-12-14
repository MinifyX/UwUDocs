package app.uwudocs

/** The Rust side (apps/mobile/src/platform/android.rs). */
object UwuNative {
    init {
        // NativeActivity opens the library itself, but only System.loadLibrary makes its JNI
        // functions known to this class loader.
        System.loadLibrary("uwudocs_mobile")
    }

    /** Android's Back: the interface steps back one level, or the app goes to the background. */
    @JvmStatic
    external fun back()

    /**
     * The end of a scan or a pick: a file (name, type, bytes), an error, or neither (cancelled).
     * Called once for each `scan` or `pickFile`, from any thread.
     */
    @JvmStatic
    external fun finished(name: String?, contentType: String?, bytes: ByteArray?, error: String?)
}
