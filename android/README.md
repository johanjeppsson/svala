# Svala for Android TV

Compose for TV app in `tv/`. `core/` holds the API client and models; the coming phone app will
share it.

## Build

Needs JDK 17 and the Android SDK (`ANDROID_HOME`, or `sdk.dir` in `local.properties`).

```sh
./gradlew :core:testDebugUnitTest :tv:lintDebug   # tests and lint
./gradlew :tv:assembleRelease                      # tv/build/outputs/apk/release/tv-release.apk
```

Judge speed on release builds only: debug builds aren't optimized and are much slower.

Release builds are signed with the key in `SVALA_KEYSTORE` (with `SVALA_KEYSTORE_PASSWORD`,
`SVALA_KEY_ALIAS`, `SVALA_KEY_PASSWORD`) if set, else with the local debug key. Android only
updates an installed app from an APK signed with the same key, so stick to one source.

CI builds the release APK for every change under `android/`; download it from the run's
artifacts.

## Install on a TV

On the TV: Settings → Device Preferences → About → press *Build* seven times, then turn on
Developer options → Network debugging (or USB debugging). Then:

```sh
adb connect <tv-address>:5555     # accept the prompt on the TV
adb install -r tv/build/outputs/apk/release/tv-release.apk
```

On first start, enter the server's address (e.g. `192.168.1.20`; port 8580 is assumed).
