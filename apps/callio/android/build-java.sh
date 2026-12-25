#!/bin/sh
# Compiles the Java part into android/callio.jar. Run it after changing android/java.
# Needs JAVA_HOME and ANDROID_HOME, and platform 35 or the one in ANDROID_PLATFORM.
set -eu
cd "$(dirname "$0")"
classes=$(mktemp -d)
trap 'rm -rf "$classes"' EXIT
"$JAVA_HOME/bin/javac" --release 11 -encoding UTF-8 -Xlint:all,-options -Werror \
    -classpath "$ANDROID_HOME/platforms/${ANDROID_PLATFORM:-android-35}/android.jar" \
    -d "$classes" java/src/dev/elysionlabs/callio/*.java
"$JAVA_HOME/bin/jar" --create --file callio.jar --date 2025-01-01T00:00:00Z -C "$classes" .
