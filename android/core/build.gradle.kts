plugins {
    alias(libs.plugins.android.library)
    alias(libs.plugins.kotlin.serialization)
}

android {
    namespace = "app.svala.core"
    compileSdk {
        version = release(37) { minorApiLevel = 2 }
    }
    defaultConfig {
        minSdk = 26
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    api(libs.okhttp)
    api(libs.serialization.json)
    api(libs.coroutines.android)
    implementation(libs.datastore.preferences)
    // App state shared by the TV and phone apps (see AppViewModel): view model and
    // Compose snapshot state, no UI.
    api(libs.lifecycle.viewmodel)
    api(platform(libs.compose.bom))
    api(libs.compose.runtime)
    // Playback shared by both apps (see Playback).
    api(libs.media3.exoplayer)
    implementation(libs.media3.okhttp)
    testImplementation(libs.junit)
    testImplementation(libs.okhttp.mockwebserver)
    testImplementation(libs.coroutines.test)
}
