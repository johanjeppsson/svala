plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

android {
    namespace = "app.svala.tv"
    compileSdk {
        version = release(37) { minorApiLevel = 2 }
    }
    defaultConfig {
        applicationId = "app.svala.tv"
        minSdk = 26
        targetSdk = 37
        versionCode = rootProject.extra["svalaVersionCode"] as Int
        versionName = rootProject.extra["svalaVersionName"] as String
    }
    signingConfigs {
        // Release signing comes from the environment (CI secrets, or your own key). Without
        // it, release builds are signed with the local debug key: fine for sideloading on
        // your own TV, but each machine's builds can't update each other's installs.
        val store = System.getenv("SVALA_KEYSTORE")
        if (store != null) {
            create("release") {
                storeFile = file(store)
                storePassword = System.getenv("SVALA_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("SVALA_KEY_ALIAS")
                keyPassword = System.getenv("SVALA_KEY_PASSWORD")
            }
        }
    }
    buildTypes {
        release {
            // Shrunk and optimized: debug builds are several times slower and say nothing
            // about how the app feels.
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.findByName("release") ?: signingConfigs.getByName("debug")
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures {
        compose = true
    }
    lint {
        // Adaptive icons still need the -v26 folder for aapt.
        disable += "ObsoleteSdkInt"
        warningsAsErrors = true
    }
}

dependencies {
    implementation(project(":core"))
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.foundation)
    implementation(libs.compose.ui.tooling.preview)
    debugImplementation(libs.compose.ui.tooling)
    implementation(libs.tv.material)
    implementation(libs.activity.compose)
    implementation(libs.lifecycle.viewmodel.compose)
    implementation(libs.lifecycle.runtime.compose)
    implementation(libs.media3.exoplayer)
    implementation(libs.media3.ui)
    implementation(libs.media3.okhttp)
    implementation(libs.coil.compose)
    implementation(libs.coil.okhttp)
    // Installs the libraries' baseline profiles at install time, so Compose code is
    // precompiled instead of interpreted on first use.
    implementation(libs.profileinstaller)
}
