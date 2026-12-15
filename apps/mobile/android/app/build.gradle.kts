plugins {
    id("com.android.application")
}

// Local release builds can be signed with UwUDocs' key; otherwise the APK stays unsigned.
val keystorePath: String? = System.getenv("UWUDOCS_ANDROID_KEYSTORE")

android {
    compileSdk = 37
    namespace = "app.uwudocs"
    defaultConfig {
        applicationId = "app.uwudocs"
        minSdk = 29
        targetSdk = 36
        versionCode = (System.getenv("UWUDOCS_ANDROID_VERSION_CODE") ?: "1").toInt()
        versionName = System.getenv("UWUDOCS_ANDROID_VERSION_NAME") ?: "0.0.0"
    }
    signingConfigs {
        if (keystorePath != null) {
            create("release") {
                storeFile = file(keystorePath)
                storePassword = System.getenv("UWUDOCS_ANDROID_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("UWUDOCS_ANDROID_KEY_ALIAS")
                keyPassword = System.getenv("UWUDOCS_ANDROID_KEY_PASSWORD")
                storeType = "pkcs12"
            }
        }
    }
    buildTypes {
        getByName("debug") {
            // Next to an installed UwUDocs instead of over it.
            applicationIdSuffix = ".dev"
            isDebuggable = true
            isJniDebuggable = true
        }
        getByName("release") {
            isMinifyEnabled = true
            if (keystorePath != null) signingConfig = signingConfigs.getByName("release")
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }
    packaging {
        // The library is stripped by scripts/android.sh already.
        jniLibs.keepDebugSymbols.add("**/*.so")
        // NativeActivity loads the library from the APK's folder on disk.
        jniLibs.useLegacyPackaging = true
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    // FileProvider, for handing a downloaded document to a viewer app.
    implementation("androidx.core:core-ktx:1.16.0")
    // The document camera, from Google Play services (Scanner.kt).
    implementation("com.google.android.gms:play-services-mlkit-document-scanner:16.0.0")
}
