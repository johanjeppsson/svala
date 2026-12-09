plugins {
    alias(libs.plugins.android.application) apply false
    alias(libs.plugins.android.library) apply false
    alias(libs.plugins.kotlin.compose) apply false
    alias(libs.plugins.kotlin.serialization) apply false
}

// Every commit gets a higher version, so an app can tell when its server offers a newer build
// (see Updater). Needs the full history: CI checks out with fetch-depth 0.
val commitCount: Int = providers.exec {
    commandLine("git", "rev-list", "--count", "HEAD")
    isIgnoreExitValue = true
}.standardOutput.asText.get().trim().toIntOrNull() ?: 1
extra["svalaVersionCode"] = commitCount
extra["svalaVersionName"] = "0.1.$commitCount"
