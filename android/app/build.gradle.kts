plugins {
    id("com.android.application")
}

// Passed in by CI (or locally with -PversionName=… / -PversionCode=…).
val buildVersionName = (project.findProperty("versionName") as String?) ?: "0.1.0"
val buildVersionCode = ((project.findProperty("versionCode") as String?) ?: "1").toInt()

android {
    namespace = "net.seyalcraft.orustudio"
    compileSdk = 34

    defaultConfig {
        applicationId = "net.seyalcraft.orustudio"
        // 26 covers WebView `BarcodeDetector`-era APIs and modern storage paths
        // while still reaching the vast majority of active devices.
        minSdk = 26
        targetSdk = 34
        versionName = buildVersionName
        versionCode = buildVersionCode
    }

    signingConfigs {
        create("release") {
            // Self-signed key committed to the repository so CI can always produce an
            // installable, upgradeable APK. See android/README.md for the trade-off.
            storeFile = rootProject.file("oru-studio.keystore")
            storePassword = (project.findProperty("keystorePassword") as String?) ?: "orustudio"
            keyAlias = "oru-studio"
            keyPassword = (project.findProperty("keyPassword") as String?) ?: "orustudio"
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            isShrinkResources = false
            signingConfig = signingConfigs.getByName("release")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    // Lint must never gate a release build: the runtime binary is produced by
    // Cargo and simply dropped into assets/, which lint cannot see.
    lint {
        checkReleaseBuilds = false
        abortOnError = false
    }
}
