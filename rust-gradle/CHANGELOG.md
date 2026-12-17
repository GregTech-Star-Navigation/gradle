# Changelog

## 0.3.3 - 2026-12-17

- Validate Java project paths, source trees, and build directories before use.
- Stage compiled classes, resources, and JARs before publication and restore prior files if a directory publication fails.

## 0.3.2 - 2026-11-28

- Verify local Maven POM and JAR artifacts with optional `.sha256` sidecars.
- Preserve repository declaration offsets when DSL comments contain multibyte text.

## 0.3.1 - 2026-11-28

- Fix offline Maven POM inheritance, BOM metadata, and non-compile dependency filtering.
- Keep POM-only artifacts out of Java compiler classpaths.
- Preserve UTF-8 text while stripping DSL comments.

## 0.3.0 - 2026-11-28

- Add offline Maven coordinate and POM dependency resolution.
- Add Java classpaths for Maven and included-project JAR dependencies.
- Add a multi-project Java fixture covering `:api` project paths and local Maven JARs.
