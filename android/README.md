# Svala for Android

Two apps that share everything but their screens:

- `tv/`: Android TV (Compose for TV, D-pad).
- `phone/`: phones and tablets (Compose Material 3, touch).
- `core/`: what both use: the API client and models, app state and navigation
  (`AppViewModel`), the loaded content and the copy kept for the next start (`Catalog`),
  playback (`Playback`) and text formatting (`Format.kt`). A behavior both apps should have
  belongs here, so they don't drift apart.

## Build

Needs JDK 17 and the Android SDK (`ANDROID_HOME`, or `sdk.dir` in `local.properties`).

```sh
./gradlew :core:testDebugUnitTest :tv:lintDebug :phone:lintDebug   # tests and lint
./gradlew :tv:assembleRelease      # tv/build/outputs/apk/release/tv-release.apk
./gradlew :phone:assembleRelease   # phone/build/outputs/apk/release/phone-release.apk
```

Judge speed on release builds only: debug builds aren't optimized and are much slower.

Release builds are signed with the key in `SVALA_KEYSTORE` (with `SVALA_KEYSTORE_PASSWORD`,
`SVALA_KEY_ALIAS`, `SVALA_KEY_PASSWORD`) if set, else with the local debug key. Android only
updates an installed app from an APK signed with the same key, so stick to one source.

CI builds both release APKs for every change under `android/`; download them from the run's
artifacts.

## Install on a TV

On the TV: Settings → Device Preferences → About → press *Build* seven times, then turn on
Developer options → Network debugging (or USB debugging). Then:

```sh
adb connect <tv-address>:5555     # accept the prompt on the TV
adb install -r tv/build/outputs/apk/release/tv-release.apk
```

## Install on a phone

Download `phone-release.apk` from a CI run (or build it) and open it on the phone, allowing
installs from that source when asked. Or with USB debugging on: `adb install -r
phone/build/outputs/apk/release/phone-release.apk`.

On first start (either app), enter the server's address (e.g. `192.168.1.20`; port 8580 is assumed).
