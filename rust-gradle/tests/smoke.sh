#!/usr/bin/env bash
set -euo pipefail

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
FIXTURE="tests/fixtures/minimal-java"
MAVEN_FIXTURE="tests/fixtures/maven-multi"
export CARGO_HOME="${CARGO_HOME:-D:/dev/cargo}"
export RUSTUP_HOME="${RUSTUP_HOME:-D:/dev/rustup}"
export PATH="/d/dev/cargo/bin:/d/dev/rustup/toolchains/1.100-x86_64-pc-windows-msvc/bin:$PATH"

cd "$ROOT"
rm -rf "$FIXTURE/build"
rm -rf "$MAVEN_FIXTURE/build" "$MAVEN_FIXTURE/api/build" "$MAVEN_FIXTURE/app/build"
bash "$MAVEN_FIXTURE/build-fixture.sh"
test -f "$MAVEN_FIXTURE/maven-repo/fixture/helper/1.0/helper-1.0.jar"
cargo run -p gradle-rs-cli -- build --project-dir "$FIXTURE"
test -f "$FIXTURE/build/classes/java/main/demo/Hello.class"
test -f "$FIXTURE/build/resources/main/message.txt"
test -f "$FIXTURE/build/libs/minimal-java.jar"

if command -v jar >/dev/null 2>&1; then
    jar tf "$FIXTURE/build/libs/minimal-java.jar" | grep -qx 'demo/Hello.class'
    jar tf "$FIXTURE/build/libs/minimal-java.jar" | grep -qx 'message.txt'
fi

cargo run -p gradle-rs-cli -- :app:build --project-dir "$MAVEN_FIXTURE"
test -f "$MAVEN_FIXTURE/api/build/libs/api.jar"
test -f "$MAVEN_FIXTURE/app/build/classes/java/main/fixture/app/App.class"

cargo run -p gradle-rs-cli -- clean --project-dir "$FIXTURE"
test ! -e "$FIXTURE/build"
printf '%s\n' 'gradle-rs smoke: ok'
