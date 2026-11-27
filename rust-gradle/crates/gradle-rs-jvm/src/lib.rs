use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JdkInstallation {
    pub home: PathBuf,
    pub javac: PathBuf,
    pub jar: PathBuf,
    pub java: Option<PathBuf>,
    pub major: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandResult {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl CommandResult {
    pub fn succeeded(&self) -> bool {
        self.code == Some(0)
    }
}

pub fn detect_jdk(home: Option<&Path>) -> Result<JdkInstallation, String> {
    let home = match home {
        Some(path) => path.to_path_buf(),
        None => env::var_os("JAVA_HOME")
            .map(PathBuf::from)
            .or_else(|| executable_home("javac"))
            .ok_or_else(|| {
                "Java toolchain not found: set JAVA_HOME or add javac to PATH".to_owned()
            })?,
    };

    let bin = home.join("bin");
    let javac = executable_in(&bin, "javac")
        .ok_or_else(|| format!("Java toolchain at {} has no javac", home.display()))?;
    let jar = executable_in(&bin, "jar")
        .ok_or_else(|| format!("Java toolchain at {} has no jar", home.display()))?;
    let java = executable_in(&bin, "java");
    let version = run(&javac, &["-version"])?;
    let version_text = format!("{}\n{}", version.stdout, version.stderr);
    let major = parse_java_major(&version_text)
        .ok_or_else(|| format!("unable to parse javac version: {}", version_text.trim()))?;

    Ok(JdkInstallation {
        home,
        javac,
        jar,
        java,
        major,
    })
}

pub fn parse_java_major(text: &str) -> Option<u32> {
    for token in text.split_whitespace() {
        let token = token.trim_matches(|ch: char| !ch.is_ascii_digit() && ch != '.');
        if token.is_empty() {
            continue;
        }
        let first = token.split('.').next()?.parse::<u32>().ok()?;
        if first == 1 {
            let second = token.split('.').nth(1)?.parse::<u32>().ok()?;
            return Some(second);
        }
        if token.chars().next()?.is_ascii_digit() {
            return Some(first);
        }
    }
    None
}

pub fn compile_java(
    jdk: &JdkInstallation,
    sources: &[PathBuf],
    output_dir: &Path,
    classpath: &[PathBuf],
    release: Option<&str>,
    source: Option<&str>,
    target: Option<&str>,
) -> Result<CommandResult, String> {
    fs::create_dir_all(output_dir)
        .map_err(|error| format!("create javac output {}: {error}", output_dir.display()))?;
    if sources.is_empty() {
        return Ok(CommandResult {
            code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
        });
    }

    let mut args = vec![
        OsString::from("-d"),
        normalize_external_path(output_dir).into_os_string(),
    ];
    if !classpath.is_empty() {
        args.push(OsString::from("-classpath"));
        let classpath = classpath
            .iter()
            .map(|path| normalize_external_path(path).into_os_string())
            .collect::<Vec<_>>();
        args.push(env::join_paths(classpath).map_err(|error| format!("join classpath: {error}"))?);
    }
    if let Some(release) = release {
        if jdk.major >= 9 {
            args.push(OsString::from("--release"));
            args.push(OsString::from(release));
        } else {
            args.push(OsString::from("-source"));
            args.push(OsString::from(release));
            args.push(OsString::from("-target"));
            args.push(OsString::from(release));
        }
    } else {
        if let Some(source) = source {
            args.push(OsString::from("-source"));
            args.push(OsString::from(source));
        }
        if let Some(target) = target {
            args.push(OsString::from("-target"));
            args.push(OsString::from(target));
        }
    }
    args.extend(
        sources
            .iter()
            .map(|source| normalize_external_path(source).into_os_string()),
    );
    run_os(&jdk.javac, &args)
}

pub fn create_jar(
    jdk: &JdkInstallation,
    classes_dir: &Path,
    resources_dir: &Path,
    output: &Path,
) -> Result<CommandResult, String> {
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("create jar output {}: {error}", parent.display()))?;
    }
    if output.exists() {
        fs::remove_file(output)
            .map_err(|error| format!("remove old jar {}: {error}", output.display()))?;
    }
    if !classes_dir.is_dir() {
        fs::create_dir_all(classes_dir)
            .map_err(|error| format!("create jar input {}: {error}", classes_dir.display()))?;
    }
    let mut args = vec![
        OsString::from("cf"),
        normalize_external_path(output).into_os_string(),
        OsString::from("-C"),
        normalize_external_path(classes_dir).into_os_string(),
        OsString::from("."),
    ];
    if resources_dir.is_dir() {
        args.extend([
            OsString::from("-C"),
            normalize_external_path(resources_dir).into_os_string(),
            OsString::from("."),
        ]);
    }
    run_os(&jdk.jar, &args)
}

pub fn run(program: &Path, args: &[&str]) -> Result<CommandResult, String> {
    let args = args
        .iter()
        .map(|arg| OsString::from(arg))
        .collect::<Vec<_>>();
    run_os(program, &args)
}

fn run_os(program: &Path, args: &[OsString]) -> Result<CommandResult, String> {
    let program = normalize_external_path(program);
    let output: Output = Command::new(&program)
        .args(args)
        .output()
        .map_err(|error| format!("execute {}: {error}", program.display()))?;
    Ok(CommandResult {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

fn normalize_external_path(path: &Path) -> PathBuf {
    let value = path.as_os_str().to_string_lossy();
    if let Some(rest) = value.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!("\\\\{}", rest));
    }
    if let Some(rest) = value.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    path.to_path_buf()
}

fn executable_home(name: &str) -> Option<PathBuf> {
    let executable = executable_from_path(name)?;
    executable.parent()?.parent().map(Path::to_path_buf)
}

fn executable_in(bin: &Path, name: &str) -> Option<PathBuf> {
    let candidates = if cfg!(windows) {
        vec![bin.join(format!("{name}.exe")), bin.join(name)]
    } else {
        vec![bin.join(name)]
    };
    candidates.into_iter().find(|path| path.is_file())
}

fn executable_from_path(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    for dir in env::split_paths(&path) {
        if let Some(found) = executable_in(&dir, name) {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_legacy_java_versions() {
        assert_eq!(parse_java_major("javac 1.8.0_402"), Some(8));
        assert_eq!(parse_java_major("javac 11.0.24"), Some(11));
        assert_eq!(parse_java_major("javac 25.0.5"), Some(25));
    }

    #[test]
    fn rejects_missing_version() {
        assert_eq!(parse_java_major("javac unknown"), None);
    }

    #[test]
    fn strips_windows_verbatim_prefixes_for_external_tools() {
        assert_eq!(
            normalize_external_path(Path::new(r"\\?\C:\build\classes")),
            PathBuf::from(r"C:\build\classes")
        );
        assert_eq!(
            normalize_external_path(Path::new(r"\\?\UNC\server\share\build")),
            PathBuf::from(r"\\server\share\build")
        );
        assert_eq!(
            normalize_external_path(Path::new(r"C:\build\classes")),
            PathBuf::from(r"C:\build\classes")
        );
    }
}
