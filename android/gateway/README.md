# Kopermail Android gateway

This is the first Android slice of the gateway. It hosts the Microsoft session
in a WebView and connects to that WebView's app-local DevTools endpoint over an
abstract `LocalSocket`.

The build is intentionally Gradle-free for now: the checked-in `build.sh`
uses the Android SDK's `aapt2`, `javac`, and `d8`. This keeps the prototype
small while the WebView/CDP behaviour is validated on the target emulator.

## Build

```sh
ANDROID_SDK_ROOT="$HOME/Android/Sdk" ./build.sh
adb install -r build/kopermail-gateway.apk
```

The app currently exposes the local WebView bridge inside the process and
shows the current page URL. The next slice will put the existing gateway hello,
TLS certificate pinning, and NUL-delimited CDP relay in front of this bridge.

