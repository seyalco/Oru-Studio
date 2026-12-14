# Oru Studio for Android

An installable build of Oru Studio that runs the **same** Rust runtime and the
**same** HTML/CSS/JS interface as the desktop app — no separate mobile codebase
and no cloud account.

```
app/src/main/assets/oru-studio   <- the Cargo-built runtime, staged by CI (not committed)
app/src/main/java/.../MainActivity.java
oru-studio.keystore              <- self-signed signing key (see below)
```

## How it works

`MainActivity` copies the runtime out of `assets/` into `filesDir` (via
`rename(2)`, so an upgrade never hits `ETXTBSY`), starts it with
`--no-browser --port 3365 --workspace filesDir/workspace`, reads the URL it
announces on stdout, and loads it in a full-screen `WebView`. The workspace
lives on the device, so the app keeps working offline; **Device Sync (LAN)** in
the Publish view pulls or pushes only the files whose hash actually differs.

## Building

CI builds it in the `android-apk` job of `.github/workflows/release.yml`:

```bash
cargo build --release --target aarch64-linux-android --bin oru-studio
cp target/aarch64-linux-android/release/oru-studio android/app/src/main/assets/oru-studio
gradle -p android -PversionName=0.1.0 -PversionCode=100 assembleRelease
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
