# Changelog

## 0.3.1 - 2026-11-28

- Fix offline Maven POM inheritance, BOM metadata, and non-compile dependency filtering.
- Keep POM-only artifacts out of Java compiler classpaths.
- Preserve UTF-8 text while stripping DSL comments.

## 0.3.0 - 2026-11-28

- Add offline Maven coordinate and POM dependency resolution.
- Add Java classpaths for Maven and included-project JAR dependencies.
- Add a multi-project Java fixture covering `:api` project paths and local Maven JARs.
