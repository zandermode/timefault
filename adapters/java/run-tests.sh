#!/usr/bin/env bash
# Compile and run the Java adapter tests (JDK 17+).
# - Dependency-free tests: VirtualClockTest, VirtualScheduledExecutorTest
# - JUnit 5 extension tests: downloaded JUnit Platform console standalone jar
#   (set JUNIT_CONSOLE_JAR to reuse a local copy; cached in build/ otherwise).
set -euo pipefail
cd "$(dirname "$0")"
OUT="build/classes"
JOUT="build/junit5-classes"
JAR="${JUNIT_CONSOLE_JAR:-build/junit-platform-console-standalone-1.10.2.jar}"
JUNIT_URL="https://repo1.maven.org/maven2/org/junit/platform/junit-platform-console-standalone/1.10.2/junit-platform-console-standalone-1.10.2.jar"
rm -rf build
mkdir -p "$OUT" "$JOUT"

case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) SEP=';' ;;
  *) SEP=':' ;;
esac

if [ ! -f "$JAR" ]; then
  echo "Downloading JUnit Platform console jar..."
  curl -fsSL --max-time 120 -o "$JAR" "$JUNIT_URL"
fi

javac -d "$OUT" $(find src/main/java src/test/java -name '*.java')
java -cp "$OUT" com.timefault.VirtualClockTest
java -cp "$OUT" com.timefault.VirtualScheduledExecutorTest

# JUnit 5 extension (compiled against the console standalone jar).
if [ "$SEP" = ";" ]; then
  CP="$(cygpath -m "$OUT")$(cygpath -m ";")$(cygpath -m "$JOUT")"
  JAR_W="$(cygpath -m "$JAR")"
else
  CP="$OUT:$JOUT"
  JAR_W="$JAR"
fi
javac -cp "$(cygpath -m "$OUT" 2>/dev/null || echo "$OUT")$SEP$(cygpath -m "$JAR" 2>/dev/null || echo "$JAR")" \
  -d "$JOUT" $(find src/junit5/java src/junit5-test/java -name '*.java')
java -jar "$JAR_W" execute --class-path "$CP" --scan-class-path "$JOUT" --disable-banner --details=summary
