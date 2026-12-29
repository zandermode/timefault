#!/usr/bin/env bash
# Compile and run the dependency-free Java adapter tests (JDK 17+).
set -euo pipefail
cd "$(dirname "$0")"
OUT="build/classes"
rm -rf build
mkdir -p "$OUT"
javac -d "$OUT" $(find src/main/java src/test/java -name '*.java')
java -cp "$OUT" com.timefault.VirtualClockTest
