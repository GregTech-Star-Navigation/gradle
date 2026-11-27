use gradle_rs_engine::{discover_build, execute, list_tasks, task_plan};
use std::path::PathBuf;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const HELP: &str = "gradle-rs - Rust Gradle compatibility baseline\n\nUsage:\n  gradle-rs [--dry-run] tasks [--project-dir DIR]\n  gradle-rs [--dry-run] <task> [--project-dir DIR]\n  gradle-rs --version\n  gradle-rs --help\n\nBuilt-in tasks include build, clean, compileJava, processResources, classes, and jar.\n";

pub fn run<I, S>(arguments: I) -> Result<String, String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let arguments = arguments.into_iter().map(Into::into).collect::<Vec<_>>();
    if arguments
        .iter()
        .any(|argument| argument == "--help" || argument == "-h")
    {
        return Ok(HELP.to_owned());
    }
    if arguments
        .iter()
        .any(|argument| argument == "--version" || argument == "-v")
    {
        return Ok(format!("gradle-rs {VERSION}"));
    }

    let mut project_dir = PathBuf::from(".");
    let mut dry_run = false;
    let mut command = None;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--dry-run" => dry_run = true,
            "--project-dir" | "-p" => {
                index += 1;
                let value = arguments
                    .get(index)
                    .ok_or_else(|| "--project-dir requires a directory".to_owned())?;
                project_dir = PathBuf::from(value);
            }
            value if value.starts_with("--project-dir=") => {
                project_dir = PathBuf::from(value.trim_start_matches("--project-dir="));
            }
            "tasks" => {
                if command.is_some() {
                    return Err("only one build command may be specified".to_owned());
                }
                command = Some(arguments[index].clone());
            }
            option if option.starts_with('-') => return Err(format!("unknown option: {option}")),
            value => {
                if command.replace(value.to_owned()).is_some() {
                    return Err("only one build command may be specified".to_owned());
                }
            }
        }
        index += 1;
    }

    let command = command.unwrap_or_else(|| "build".to_owned());
    let build = discover_build(&project_dir).map_err(|error| error.to_string())?;
    if command == "tasks" {
        return Ok(list_tasks(&build).join("\n"));
    }
    let requested = command.as_str();
    if dry_run {
        return task_plan(&build, requested)
            .map(|plan| plan.join("\n"))
            .map_err(|error| error.to_string());
    }
    execute(&build, requested, false)
        .map(|report| report.text())
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn project() -> PathBuf {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("gradle-rs-cli-{id}"));
        fs::create_dir_all(root.join("src/main/java")).unwrap();
        fs::write(root.join("settings.gradle"), "rootProject.name = 'demo'\n").unwrap();
        fs::write(root.join("build.gradle"), "plugins { id 'java' }\n").unwrap();
        root
    }

    #[test]
    fn help_and_version_do_not_require_a_project() {
        assert!(run(["--help"]).unwrap().contains("Usage:"));
        assert_eq!(run(["--version"]).unwrap(), format!("gradle-rs {VERSION}"));
    }

    #[test]
    fn dry_run_build_lists_dependencies() {
        let root = project();
        let output = run([
            "build",
            "--dry-run",
            "--project-dir",
            root.to_str().unwrap(),
        ])
        .unwrap();
        assert!(output.contains(":compileJava"));
        assert!(output.ends_with(":build"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn accepts_task_paths_and_reports_unknown_tasks() {
        let root = project();
        let output = run([
            ":compileJava",
            "--dry-run",
            "--project-dir",
            root.to_str().unwrap(),
        ])
        .unwrap();
        assert_eq!(output, ":compileJava");
        let error = run(["not-a-task", "--project-dir", root.to_str().unwrap()]).unwrap_err();
        assert!(error.contains("unknown task"));
        fs::remove_dir_all(root).unwrap();
    }
}
