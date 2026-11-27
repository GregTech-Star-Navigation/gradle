use gradle_rs_jvm::{compile_java, create_jar, detect_jdk, JdkInstallation};
use gradle_rs_maven::{
    parse_dependencies, parse_project_dependencies, parse_repositories, Coordinate, MavenResolver,
};
use gradle_rs_model::{
    BuildModel, FileSnapshot, ProjectModel, ResolvedDependency, TaskAction, TaskModel, TaskSnapshot,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildError {
    pub message: String,
}

impl BuildError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for BuildError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for BuildError {}

impl From<String> for BuildError {
    fn from(message: String) -> Self {
        Self::new(message)
    }
}

pub fn discover_build(project_dir: impl AsRef<Path>) -> Result<BuildModel, BuildError> {
    discover_build_with_maven_repo(project_dir, None)
}

pub fn discover_build_with_maven_repo(
    project_dir: impl AsRef<Path>,
    maven_repo: Option<&Path>,
) -> Result<BuildModel, BuildError> {
    let root_dir = fs::canonicalize(project_dir.as_ref()).map_err(|error| {
        BuildError::new(format!(
            "project directory {}: {error}",
            project_dir.as_ref().display()
        ))
    })?;
    let settings = find_settings(&root_dir)?;
    let settings_text = fs::read_to_string(&settings)
        .map_err(|error| BuildError::new(format!("read {}: {error}", settings.display())))?;
    let settings_model = parse_settings(&settings_text, &settings)?;

    let root_name = settings_model.root_name.clone().unwrap_or_else(|| {
        root_dir
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("root")
            .to_owned()
    });
    let mut projects = BTreeMap::new();
    let root_script = find_build_script(&root_dir)?;
    let root_config = root_script
        .as_ref()
        .map(|path| parse_build_script(path, maven_repo))
        .transpose()?;
    let mut root = ProjectModel::new(":".to_owned(), root_name, root_dir.clone());
    apply_build_config(&mut root, root_config.as_ref())?;
    install_builtin_tasks(&mut root, &settings_model.includes);
    projects.insert(":".to_owned(), root);

    for include in settings_model.includes {
        let path = normalize_project_path(&include);
        let dir = root_dir.join(project_dir_from_path(&path));
        if !dir.is_dir() {
            return Err(BuildError::new(format!(
                "included project {path} directory does not exist: {}",
                dir.display()
            )));
        }
        let script = find_build_script(&dir)?;
        let config = script
            .as_ref()
            .map(|file| parse_build_script(file, maven_repo))
            .transpose()?;
        let name = dir
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("project")
            .to_owned();
        let mut project = ProjectModel::new(path.clone(), name, dir);
        apply_build_config(&mut project, config.as_ref())?;
        install_builtin_tasks(&mut project, &[]);
        projects.insert(path, project);
    }

    Ok(BuildModel {
        root_dir,
        root_project: ":".to_owned(),
        projects,
    })
}

pub fn list_tasks(build: &BuildModel) -> Vec<String> {
    build
        .projects
        .values()
        .flat_map(|project| {
            project
                .tasks
                .keys()
                .map(move |task| task_path(&project.path, task))
        })
        .collect()
}

pub fn task_plan(build: &BuildModel, requested: &str) -> Result<Vec<String>, BuildError> {
    let (project_path, task_name) = split_task_path(build, requested)?;
    let root = task_path(&project_path, &task_name);
    let mut planned = Vec::new();
    let mut visiting = BTreeSet::new();
    let mut visited = BTreeSet::new();
    visit_task(build, &root, &mut visiting, &mut visited, &mut planned)?;
    Ok(planned)
}

pub fn execute(
    build: &BuildModel,
    requested: &str,
    dry_run: bool,
) -> Result<ExecutionReport, BuildError> {
    let plan = task_plan(build, requested)?;
    let mut report = ExecutionReport {
        plan: plan.clone(),
        snapshots: Vec::new(),
    };
    if dry_run {
        return Ok(report);
    }
    let mut jdk = None;
    for full_path in plan {
        let (project_path, task_name) = split_task_path(build, &full_path)?;
        let project = build
            .project(&project_path)
            .ok_or_else(|| BuildError::new(format!("unknown project {project_path}")))?;
        let task = project
            .tasks
            .get(&task_name)
            .ok_or_else(|| BuildError::new(format!("unknown task {full_path}")))?;
        if task.action == TaskAction::Noop {
            continue;
        }
        if matches!(
            task.action,
            TaskAction::CompileJava | TaskAction::ProcessResources | TaskAction::Jar
        ) && !project.java_plugin
        {
            return Err(BuildError::new(format!(
                "Java plugin is required for {} in project {}",
                task.name, project.path
            )));
        }
        if matches!(task.action, TaskAction::CompileJava | TaskAction::Jar) && jdk.is_none() {
            jdk = Some(detect_jdk(None).map_err(BuildError::new)?);
        }
        let classpath = if task.action == TaskAction::CompileJava {
            classpath_for_project(build, &project_path)?
        } else {
            Vec::new()
        };
        let snapshot = execute_task(project, task, jdk.as_ref(), &classpath)?;
        report.snapshots.push(snapshot);
    }
    Ok(report)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionReport {
    pub plan: Vec<String>,
    pub snapshots: Vec<TaskSnapshot>,
}

impl ExecutionReport {
    pub fn text(&self) -> String {
        self.plan.join("\n")
    }
}

#[derive(Debug, Default)]
struct SettingsModel {
    root_name: Option<String>,
    includes: Vec<String>,
}

#[derive(Debug, Default)]
struct BuildConfig {
    java_plugin: bool,
    source_compatibility: Option<String>,
    target_compatibility: Option<String>,
    repositories: Vec<PathBuf>,
    dependencies: Vec<Coordinate>,
    project_dependencies: Vec<String>,
}

fn find_settings(root_dir: &Path) -> Result<PathBuf, BuildError> {
    ["settings.gradle.kts", "settings.gradle"]
        .iter()
        .map(|name| root_dir.join(name))
        .find(|path| path.is_file())
        .ok_or_else(|| {
            BuildError::new(format!(
                "no settings.gradle or settings.gradle.kts in {}",
                root_dir.display()
            ))
        })
}

fn find_build_script(dir: &Path) -> Result<Option<PathBuf>, BuildError> {
    Ok(["build.gradle.kts", "build.gradle"]
        .iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file()))
}

fn parse_settings(text: &str, file: &Path) -> Result<SettingsModel, BuildError> {
    let mut model = SettingsModel::default();
    for (line_number, raw_line) in text.lines().enumerate() {
        let line = strip_comment(raw_line).trim();
        if line.is_empty() || line == "{" || line == "}" {
            continue;
        }
        if let Some(value) = assignment_value(line, "rootProject.name") {
            model.root_name =
                Some(unquote(value).ok_or_else(|| unsupported(file, line_number + 1, line))?);
            continue;
        }
        if line.starts_with("include") {
            let values = quoted_values(line);
            if values.is_empty() {
                return Err(unsupported(file, line_number + 1, line));
            }
            for value in values {
                let value = normalize_project_path(&value);
                if value != ":" {
                    model.includes.push(value);
                }
            }
            continue;
        }
        if is_supported_structural_line(line) {
            continue;
        }
        return Err(unsupported(file, line_number + 1, line));
    }
    model.includes.sort();
    model.includes.dedup();
    Ok(model)
}

fn parse_build_script(file: &Path, maven_repo: Option<&Path>) -> Result<BuildConfig, BuildError> {
    let text = fs::read_to_string(file)
        .map_err(|error| BuildError::new(format!("read {}: {error}", file.display())))?;
    let project_dir = file.parent().unwrap_or_else(|| Path::new("."));
    let repositories = parse_repositories(&text, project_dir, maven_repo)
        .map_err(|error| BuildError::new(format!("{}: {}", file.display(), error)))?;
    let dependencies = parse_dependencies(&text)
        .map_err(|error| BuildError::new(format!("{}: {}", file.display(), error)))?;
    let project_dependencies = parse_project_dependencies(&text);
    let mut config = BuildConfig {
        repositories,
        dependencies,
        project_dependencies,
        ..BuildConfig::default()
    };
    for (line_number, raw_line) in text.lines().enumerate() {
        let line = strip_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line.contains("doLast")
            || line.contains("doFirst")
            || line.contains("afterEvaluate")
            || line.contains("allprojects")
            || line.contains("subprojects")
            || line.starts_with("def ")
            || line.starts_with("class ")
            || line.starts_with("import ")
            || line.starts_with("tasks.")
            || line.starts_with("task ")
            || line.starts_with("project(")
        {
            return Err(unsupported(file, line_number + 1, line));
        }
        if line.contains("id 'java'")
            || line.contains("id(\"java\")")
            || line.contains("id(\'java\')")
            || line.contains("id 'java-library'")
            || line.contains("id(\"java-library\")")
            || line.contains("id(\'java-library\')")
            || line.contains("apply plugin: 'java'")
            || line.contains("apply plugin: \"java\"")
            || line.contains("apply plugin: 'java-library'")
            || line.contains("plugins { java")
            || line == "java"
            || line == "java-library"
        {
            config.java_plugin = true;
            continue;
        }
        if is_supported_structural_line(line) {
            continue;
        }
        if let Some(value) = compatibility_value(line, "sourceCompatibility") {
            config.source_compatibility = Some(value);
            continue;
        }
        if let Some(value) = compatibility_value(line, "targetCompatibility") {
            config.target_compatibility = Some(value);
            continue;
        }
        if line.starts_with("repositories")
            || line.starts_with("dependencies")
            || line.starts_with("implementation")
            || line.starts_with("api ")
            || line.starts_with("api(")
            || line.starts_with("testImplementation")
            || line.starts_with("mavenLocal")
            || line.starts_with("mavenCentral")
            || line.starts_with("maven {")
            || line.starts_with("url ")
            || line.starts_with("group ")
            || line.starts_with("version ")
            || line.starts_with("java ")
            || line.starts_with("toolchain ")
            || line.starts_with("languageVersion")
            || line.contains("JavaLanguageVersion.of")
            || line.starts_with("id ")
            || line.starts_with("id(")
            || line == "apply plugin: 'java-library'"
        {
            continue;
        }
        return Err(unsupported(file, line_number + 1, line));
    }
    Ok(config)
}

fn apply_build_config(
    project: &mut ProjectModel,
    config: Option<&BuildConfig>,
) -> Result<(), BuildError> {
    if let Some(config) = config {
        project.java_plugin = config.java_plugin;
        project.source_compatibility = config.source_compatibility.clone();
        project.target_compatibility = config.target_compatibility.clone();
        project.project_dependencies = config
            .project_dependencies
            .iter()
            .map(|path| normalize_project_path(path))
            .collect();
        if !config.dependencies.is_empty() {
            project.dependencies = MavenResolver::new(config.repositories.clone())
                .resolve(&config.dependencies)
                .map_err(|error| BuildError::new(error.to_string()))?
                .into_iter()
                .filter_map(|dependency| {
                    let jar_path = dependency.jar_path?;
                    Some(ResolvedDependency {
                        coordinate: dependency.coordinate.to_string(),
                        jar_path,
                        jar_size: dependency.jar_size,
                        jar_modified: dependency.jar_modified,
                    })
                })
                .collect();
        }
    }
    Ok(())
}

fn install_builtin_tasks(project: &mut ProjectModel, includes: &[String]) {
    project.add_task(TaskModel::new("clean", TaskAction::Clean));
    let mut compile_java = TaskModel::new("compileJava", TaskAction::CompileJava);
    for dependency in &project.project_dependencies {
        compile_java
            .dependencies
            .push(format!("{}:jar", normalize_project_path(dependency)));
    }
    project.add_task(compile_java);
    project.add_task(TaskModel::new(
        "processResources",
        TaskAction::ProcessResources,
    ));
    project.add_task(
        TaskModel::new("classes", TaskAction::Noop)
            .depends_on(&["compileJava", "processResources"]),
    );
    project.add_task(TaskModel::new("jar", TaskAction::Jar).depends_on(&["classes"]));
    let mut build = TaskModel::new("build", TaskAction::Noop).depends_on(&["jar"]);
    for include in includes {
        let path = format!("{}:build", normalize_project_path(include));
        build.dependencies.push(path);
    }
    project.add_task(build);
}

fn visit_task(
    build: &BuildModel,
    full_path: &str,
    visiting: &mut BTreeSet<String>,
    visited: &mut BTreeSet<String>,
    planned: &mut Vec<String>,
) -> Result<(), BuildError> {
    if visited.contains(full_path) {
        return Ok(());
    }
    if !visiting.insert(full_path.to_owned()) {
        return Err(BuildError::new(format!(
            "task dependency cycle at {full_path}"
        )));
    }
    let (project_path, task_name) = split_task_path(build, full_path)?;
    let project = build
        .project(&project_path)
        .ok_or_else(|| BuildError::new(format!("unknown project {project_path}")))?;
    let task = project
        .tasks
        .get(&task_name)
        .ok_or_else(|| BuildError::new(format!("unknown task {full_path}")))?;
    for dependency in &task.dependencies {
        let dependency_path = if dependency.starts_with(':') {
            dependency.clone()
        } else {
            task_path(&project_path, dependency)
        };
        visit_task(build, &dependency_path, visiting, visited, planned)?;
    }
    visiting.remove(full_path);
    visited.insert(full_path.to_owned());
    planned.push(full_path.to_owned());
    Ok(())
}

fn split_task_path(build: &BuildModel, requested: &str) -> Result<(String, String), BuildError> {
    let requested = if requested.is_empty() {
        "build"
    } else {
        requested
    };
    if !requested.starts_with(':') {
        return Ok((build.root_project.clone(), requested.to_owned()));
    }
    let mut parts = requested.rsplitn(2, ':');
    let task = parts.next().unwrap_or_default();
    let project = parts.next().unwrap_or_default();
    let project = if project.is_empty() {
        ":".to_owned()
    } else if project.starts_with(':') {
        project.to_owned()
    } else {
        format!(":{project}")
    };
    Ok((project, task.to_owned()))
}

fn task_path(project: &str, task: &str) -> String {
    if project == ":" {
        format!(":{task}")
    } else {
        format!("{project}:{task}")
    }
}

fn normalize_project_path(path: &str) -> String {
    let path = path.trim();
    if path.is_empty() || path == ":" {
        ":".to_owned()
    } else if path.starts_with(':') {
        path.to_owned()
    } else {
        format!(":{path}")
    }
}

fn project_dir_from_path(path: &str) -> PathBuf {
    normalize_project_path(path)
        .trim_start_matches(':')
        .replace(':', "/")
        .into()
}

fn classpath_for_project(
    build: &BuildModel,
    project_path: &str,
) -> Result<Vec<PathBuf>, BuildError> {
    let mut paths = Vec::new();
    let mut visited = BTreeSet::new();
    collect_project_classpath(build, project_path, &mut visited, &mut paths)?;
    Ok(paths)
}

fn collect_project_classpath(
    build: &BuildModel,
    project_path: &str,
    visited: &mut BTreeSet<String>,
    paths: &mut Vec<PathBuf>,
) -> Result<(), BuildError> {
    let project_path = normalize_project_path(project_path);
    if !visited.insert(project_path.clone()) {
        return Ok(());
    }
    let project = build
        .project(&project_path)
        .ok_or_else(|| BuildError::new(format!("unknown project dependency {project_path}")))?;
    for dependency in &project.dependencies {
        if !paths.contains(&dependency.jar_path) {
            paths.push(dependency.jar_path.clone());
        }
    }
    for dependency in &project.project_dependencies {
        collect_project_classpath(build, dependency, visited, paths)?;
        let dependency_project = build
            .project(&normalize_project_path(dependency))
            .ok_or_else(|| BuildError::new(format!("unknown project dependency {dependency}")))?;
        let jar = dependency_project
            .dir
            .join("build/libs")
            .join(format!("{}.jar", dependency_project.name));
        if !paths.contains(&jar) {
            paths.push(jar);
        }
    }
    Ok(())
}

fn execute_task(
    project: &ProjectModel,
    task: &TaskModel,
    jdk: Option<&JdkInstallation>,
    classpath: &[PathBuf],
) -> Result<TaskSnapshot, BuildError> {
    let build_dir = project.dir.join("build");
    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    match task.action {
        TaskAction::Clean => {
            if build_dir.exists() {
                fs::remove_dir_all(&build_dir).map_err(|error| {
                    BuildError::new(format!("clean {}: {error}", build_dir.display()))
                })?;
            }
        }
        TaskAction::CompileJava => {
            let source_dir = project.dir.join("src/main/java");
            let sources = collect_files(&source_dir)?
                .into_iter()
                .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("java"))
                .collect::<Vec<_>>();
            inputs = snapshots(&sources)?;
            inputs.extend(snapshots(classpath)?);
            let output_dir = build_dir.join("classes/java/main");
            let jdk =
                jdk.ok_or_else(|| BuildError::new("Java toolchain required for compileJava"))?;
            let result = compile_java(
                jdk,
                &sources,
                &output_dir,
                classpath,
                None,
                project.source_compatibility.as_deref(),
                project.target_compatibility.as_deref(),
            )?;
            ensure_success("javac", &result.code, &result.stdout, &result.stderr)?;
            outputs = snapshots(&collect_files(&output_dir)?)?;
        }
        TaskAction::ProcessResources => {
            let source_dir = project.dir.join("src/main/resources");
            let output_dir = build_dir.join("resources/main");
            let files = collect_files(&source_dir)?;
            inputs = snapshots(&files)?;
            for file in &files {
                let relative = file.strip_prefix(&source_dir).map_err(|error| {
                    BuildError::new(format!("resource path {}: {error}", file.display()))
                })?;
                let destination = output_dir.join(relative);
                if let Some(parent) = destination.parent() {
                    fs::create_dir_all(parent).map_err(|error| {
                        BuildError::new(format!("create resources {}: {error}", parent.display()))
                    })?;
                }
                fs::copy(file, &destination).map_err(|error| {
                    BuildError::new(format!("copy resource {}: {error}", file.display()))
                })?;
            }
            outputs = snapshots(&collect_files(&output_dir)?)?;
        }
        TaskAction::Jar => {
            let classes_dir = build_dir.join("classes/java/main");
            let output = build_dir.join("libs").join(format!("{}.jar", project.name));
            let resources_dir = build_dir.join("resources/main");
            let jdk = jdk.ok_or_else(|| BuildError::new("Java toolchain required for jar"))?;
            let result =
                create_jar(jdk, &classes_dir, &resources_dir, &output).map_err(BuildError::new)?;
            ensure_success("jar", &result.code, &result.stdout, &result.stderr)?;
            outputs = snapshots(&[output])?;
        }
        TaskAction::Noop => {}
    }
    Ok(TaskSnapshot {
        task_path: task_path(&project.path, &task.name),
        inputs,
        outputs,
    })
}

fn ensure_success(
    tool: &str,
    code: &Option<i32>,
    stdout: &str,
    stderr: &str,
) -> Result<(), BuildError> {
    if *code == Some(0) {
        return Ok(());
    }
    let details = if stderr.trim().is_empty() {
        stdout.trim()
    } else {
        stderr.trim()
    };
    Err(BuildError::new(format!(
        "{tool} failed with exit code {:?}: {details}",
        code
    )))
}

fn collect_files(root: &Path) -> Result<Vec<PathBuf>, BuildError> {
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    collect_files_recursively(root, &mut files)?;
    files.sort();
    Ok(files)
}

fn collect_files_recursively(root: &Path, files: &mut Vec<PathBuf>) -> Result<(), BuildError> {
    for entry in fs::read_dir(root)
        .map_err(|error| BuildError::new(format!("read {}: {error}", root.display())))?
    {
        let entry = entry.map_err(|error| {
            BuildError::new(format!(
                "read directory entry in {}: {error}",
                root.display()
            ))
        })?;
        let path = entry.path();
        if path.is_dir() {
            collect_files_recursively(&path, files)?;
        } else if path.is_file() {
            files.push(path);
        }
    }
    Ok(())
}

fn snapshots(paths: &[PathBuf]) -> Result<Vec<FileSnapshot>, BuildError> {
    paths
        .iter()
        .map(|path| {
            let metadata = fs::metadata(path)
                .map_err(|error| BuildError::new(format!("stat {}: {error}", path.display())))?;
            Ok(FileSnapshot {
                path: path.clone(),
                size: metadata.len(),
                modified: metadata.modified().ok(),
            })
        })
        .collect()
}

fn strip_comment(line: &str) -> &str {
    line.split_once("//").map(|(head, _)| head).unwrap_or(line)
}

fn assignment_value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    line.strip_prefix(key)?
        .trim()
        .strip_prefix('=')
        .map(str::trim)
}

fn compatibility_value(line: &str, key: &str) -> Option<String> {
    let value = line.split_once(key)?.1.trim().strip_prefix('=')?.trim();
    if let Some(value) = unquote(value) {
        return normalize_java_version(&value);
    }
    if let Some(start) = value.find("of(") {
        let rest = &value[start + 3..];
        return rest.split(')').next().and_then(|item| {
            normalize_java_version(item.trim().trim_matches('\'').trim_matches('"'))
        });
    }
    normalize_java_version(value.trim_end_matches(','))
}

fn normalize_java_version(value: &str) -> Option<String> {
    let value = value.trim();
    let digits = value
        .split(|character: char| !character.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    let major = match digits.as_slice() {
        ["1", version, ..] => *version,
        [version, ..] => *version,
        [] => return None,
    };
    major.parse::<u32>().ok().map(|version| version.to_string())
}

fn unquote(value: &str) -> Option<String> {
    let value = value.trim().trim_end_matches(';').trim();
    if (value.starts_with('"') && value.ends_with('"'))
        || (value.starts_with('\'') && value.ends_with('\''))
    {
        return Some(value[1..value.len() - 1].to_owned());
    }
    None
}

fn quoted_values(line: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut quote = None;
    let mut start = 0;
    for (index, character) in line.char_indices() {
        match (quote, character) {
            (None, '\'') | (None, '"') => {
                quote = Some(character);
                start = index + character.len_utf8();
            }
            (Some(expected), value) if expected == value => {
                values.push(line[start..index].to_owned());
                quote = None;
            }
            _ => {}
        }
    }
    values
}

fn is_supported_structural_line(line: &str) -> bool {
    let line = line.trim();
    line.is_empty()
        || matches!(
            line,
            "{" | "}" | ")" | "plugins" | "repositories" | "dependencies" | "java" | "toolchain"
        )
        || line.starts_with("plugins {")
        || line.starts_with("repositories {")
        || line.starts_with("dependencies {")
        || line.starts_with("java {")
        || line.starts_with("toolchain {")
        || line.starts_with("maven {")
        || line == "mavenCentral()"
        || line.starts_with("url ")
        || line.starts_with("implementation(")
        || line.starts_with("api(")
        || line.starts_with("testImplementation(")
        || line.starts_with("group =")
        || line.starts_with("version =")
        || line.starts_with("rootProject.name")
}

fn unsupported(file: &Path, line: usize, source: &str) -> BuildError {
    BuildError::new(format!(
        "unsupported build syntax in {}:{line}: {source}",
        file.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_project(settings: &str, build: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gradle-rs-test-{unique}"));
        fs::create_dir_all(root.join("src/main/java")).unwrap();
        fs::write(root.join("settings.gradle"), settings).unwrap();
        fs::write(root.join("build.gradle"), build).unwrap();
        root
    }

    #[test]
    fn discovers_java_tasks_and_includes() {
        let root = temp_project(
            "rootProject.name = 'demo'\ninclude ':child'\n",
            "plugins { id 'java' }\n",
        );
        fs::create_dir_all(root.join("child/src/main/java")).unwrap();
        fs::write(root.join("child/build.gradle"), "plugins { id 'java' }\n").unwrap();
        let build = discover_build(&root).unwrap();
        assert!(build.project(":child").is_some());
        assert_eq!(
            task_plan(&build, "build").unwrap(),
            vec![
                ":compileJava",
                ":processResources",
                ":classes",
                ":jar",
                ":child:compileJava",
                ":child:processResources",
                ":child:classes",
                ":child:jar",
                ":child:build",
                ":build"
            ]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_dynamic_build_logic_with_location() {
        let root = temp_project(
            "rootProject.name = 'demo'\n",
            "plugins { id 'java' }\ntasks.register('x') { doLast {} }\n",
        );
        let error = discover_build(&root).unwrap_err();
        assert!(error.message.contains("build.gradle:2"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_java_execution_without_java_plugin() {
        let root = temp_project("rootProject.name = 'demo'\n", "group = 'demo'\n");
        let build = discover_build(&root).unwrap();
        let error = execute(&build, "compileJava", false).unwrap_err();
        assert!(error.message.contains("Java plugin is required"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn normalizes_legacy_java_compatibility_values() {
        assert_eq!(
            normalize_java_version("JavaVersion.VERSION_1_8"),
            Some("8".to_owned())
        );
        assert_eq!(
            normalize_java_version("JavaLanguageVersion.of(17)"),
            Some("17".to_owned())
        );
        assert_eq!(normalize_java_version("21"), Some("21".to_owned()));
    }
}
