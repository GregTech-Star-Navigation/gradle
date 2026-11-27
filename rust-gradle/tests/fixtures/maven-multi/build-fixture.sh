#!/usr/bin/env bash
set -euo pipefail

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
CLASSES="$ROOT/helper-classes"
ARTIFACT="$ROOT/maven-repo/fixture/helper/1.0/helper-1.0.jar"

command -v javac >/dev/null 2>&1 || {
    printf '%s\n' 'fixture requires javac on PATH' >&2
    exit 1
}
command -v jar >/dev/null 2>&1 || {
    printf '%s\n' 'fixture requires jar on PATH' >&2
    exit 1
}

rm -rf "$CLASSES"
mkdir -p "$CLASSES" "$(dirname "$ARTIFACT")"
cd "$ROOT"
javac -d helper-classes helper-src/fixture/helper/Helper.java
rm -f maven-repo/fixture/helper/1.0/helper-1.0.jar
jar cf maven-repo/fixture/helper/1.0/helper-1.0.jar -C helper-classes .
rm -rf helper-classes

printf 'created %s\n' "$ARTIFACT"
