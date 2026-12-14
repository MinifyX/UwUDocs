# Called from Rust through JNI, so R8 must keep the names.
-keep class app.uwudocs.UwuNative { *; }
-keep class app.uwudocs.MainActivity { *; }
