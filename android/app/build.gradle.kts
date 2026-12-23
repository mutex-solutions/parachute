plugins {
    id("com.android.application")   // AGP 9: Kotlin support is built in, no kotlin-android plugin
}

// The version is the workspace version in ../Cargo.toml, so the app and the CLI
// always agree. A release build passes the tag's version in PARACHUTE_VERSION
// (see scripts/version.sh and .github/workflows/release.yml).
fun cargoVersion(): String =
    rootDir.resolve("../Cargo.toml").readLines()
        .dropWhile { it.trim() != "[workspace.package]" }
        .firstNotNullOfOrNull { Regex("""^version\s*=\s*"([^"]+)"""").find(it.trim())?.groupValues?.get(1) }
        ?: error("no [workspace.package] version in Cargo.toml")

/** 1.2.3 (or 1.2.3-rc.1) -> 10203. Each part may go up to 99. */
fun versionCodeOf(name: String): Int {
    val parts = name.substringBefore('-').split('.').map { it.toIntOrNull() ?: error("bad version $name") }
    require(parts.size == 3 && parts.all { it in 0..99 }) { "version must be MAJOR.MINOR.PATCH with parts below 100: $name" }
    return maxOf(1, parts[0] * 10000 + parts[1] * 100 + parts[2])
}

fun env(name: String): String? = System.getenv(name)?.takeIf { it.isNotBlank() }

val appVersion = env("PARACHUTE_VERSION")?.removePrefix("v") ?: cargoVersion()

// Release signing comes from the environment, never from a file in git:
//   ANDROID_KEYSTORE_FILE      path of the keystore (CI writes it from the ANDROID_KEYSTORE_B64 secret)
//   ANDROID_KEYSTORE_PASSWORD  its password
//   ANDROID_KEY_ALIAS          the key's alias
//   ANDROID_KEY_PASSWORD       the key's password
// Without them the release variant is signed with the debug key, so it still
// installs, and android/build.sh names the file "-debug-signed". See docs/maintainers/releasing.md.
val releaseKeystore = env("ANDROID_KEYSTORE_FILE")

/** Android 14's framework classes for the unit tests (Robolectric), kept in Gradle's own cache. */
val robolectricAndroid: Configuration by configurations.creating { isTransitive = false }
val androidFramework = tasks.register<Sync>("androidFramework") {
    from(robolectricAndroid)
    into(layout.buildDirectory.dir("robolectric"))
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
        versionCode = env("PARACHUTE_VERSION_CODE")?.toInt() ?: versionCodeOf(appVersion)
        versionName = appVersion
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    }
    signingConfigs {
        if (releaseKeystore != null) {
            create("release") {
                storeFile = file(releaseKeystore)
                storePassword = env("ANDROID_KEYSTORE_PASSWORD") ?: error("ANDROID_KEYSTORE_PASSWORD is not set")
                keyAlias = env("ANDROID_KEY_ALIAS") ?: error("ANDROID_KEY_ALIAS is not set")
                keyPassword = env("ANDROID_KEY_PASSWORD") ?: error("ANDROID_KEY_PASSWORD is not set")
            }
        }
    }
    buildTypes {
        release {
            // No code shrinking: the Rust core calls into Kotlin by name over JNI.
            isMinifyEnabled = false
            signingConfig = signingConfigs.findByName("release") ?: signingConfigs.getByName("debug")
        }
    }
    buildFeatures { buildConfig = true } // BuildConfig.DEBUG: what may be logged (Diag.kt)
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    testOptions {
        unitTests {
            isIncludeAndroidResources = true
            all { test ->
                // Robolectric takes the Android framework from here, not from ~/.m2 or the network.
                test.dependsOn(androidFramework)
                test.systemProperty("robolectric.offline", "true")
                test.systemProperty("robolectric.dependency.dir", androidFramework.get().destinationDir.path)
                test.maxHeapSize = "1g"
                test.maxParallelForks = 2
                test.testLogging { exceptionFormat = org.gradle.api.tasks.testing.logging.TestExceptionFormat.FULL }
            }
        }
    }
}

dependencies {
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.robolectric:robolectric:4.16")
    robolectricAndroid("org.robolectric:android-all-instrumented:14-robolectric-10818077-i7")
}
