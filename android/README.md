# Oru Studio for Android

An installable, offline-first Android build of Oru Studio that runs the **same**
Rust runtime in-process via JNI (`liboru_studio.so`) and renders the **same**
HTML/CSS/JS interface as the desktop app — no separate mobile codebase and no
cloud account.

```
app/src/main/jniLibs/arm64-v8a/liboru_studio.so  <- Cargo cdylib staged by CI (not committed)
app/src/main/java/.../MainActivity.java
oru-studio.keystore                              <- self-signed signing key (see below)
```

## How it works

`MainActivity` loads `liboru_studio.so` in-process via `System.loadLibrary("oru_studio")`,
points `ORU_WORKSPACE_DIR` at `filesDir/workspace`, calls `nativeStartServer(3365)` to
start the embedded Axum loopback server on a background Tokio runtime, and renders it
in a full-screen `WebView`. Running in-process via JNI complies cleanly with Android 10+
SELinux W^X restrictions (which block executing binaries from `filesDir`), avoids
Android 12+ Phantom Process Killer issues, and boots in milliseconds.

The workspace lives on the device, so the app works completely offline; **Device Sync (LAN)**
in the Publish view pulls or pushes only the files whose hash actually differs.

## Building

CI builds it in the `android-apk` job of `.github/workflows/release.yml`:

```bash
cargo build --release --target aarch64-linux-android --lib
mkdir -p android/app/src/main/jniLibs/arm64-v8a
cp target/aarch64-linux-android/release/liboru_studio.so \
   android/app/src/main/jniLibs/arm64-v8a/liboru_studio.so
gradle -p android -PversionName=0.2.1 -PversionCode=201 assembleRelease
```

## Signing

`oru-studio.keystore` is a **self-signed** key committed to this repository
(alias `oru-studio`, password `orustudio`) so that every CI run produces an APK
you can install *over* the previous one instead of having to uninstall first.

The trade-off is deliberate and worth stating: anyone who can read this
repository can sign a build as if it were yours. That is acceptable for a
personal, open-source, non-store app — but if you ever publish Oru Studio more
widely, move the key to a GitHub Actions secret and delete it from the tree:

```bash
gh secret set ORU_KEYSTORE_B64 --body "$(base64 -w0 oru-studio.keystore)"
gh secret set ORU_KEYSTORE_PASSWORD --body "<password>"
```
