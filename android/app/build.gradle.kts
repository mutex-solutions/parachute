plugins {
    id("com.android.application")   // AGP 9: Kotlin support is built in, no kotlin-android plugin
}

android {
    namespace = "dev.parachute.android"
    compileSdk = 36
    buildToolsVersion = "36.0.0"        // installed under ~/Android/Sdk/build-tools; stops AGP downloading another
    ndkVersion = "28.2.13676358"        // only used to strip the prebuilt .so files in src/main/jniLibs

    defaultConfig {
        applicationId = "dev.parachute.android"
        minSdk = 30                     // takeScreenshot, ACTION_IME_ENTER, currentWindowMetrics
        targetSdk = 36
        versionCode = 1
        versionName = "0.0.1"
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
}
