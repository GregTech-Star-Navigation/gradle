use gradle_rs_engine::{discover_build, execute};
use gradle_rs_jvm::detect_jdk;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

const JAVA: &str = "plugins { id 'java' }\n";
const SENTINEL: &[u8] = b"keep this file";

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("regradle-boundary-{}-{serial}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create {}: {error}", path.display()),
            }
        }
    }

    fn project(&self, settings: &str) -> PathBuf {
        let path = self.0.join("project");
        put(&path.join("settings.gradle"), settings);
        put(&path.join("build.gradle"), JAVA);
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn put(path: &Path, contents: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

#[test]
fn settings_only_accept_safe_project_segments() {
    let fixture = Fixture::new();
    let project = fixture.project("");
    for name in [
        "", ".", "..", "name.", "name ", "a/b", r"a\b", "AUX.txt", "LPT²", "a?b", "a|b",
    ] {
        for line in [
            format!("rootProject.name = '{name}'"),
            format!("include '{name}'"),
        ] {
            put(&project.join("settings.gradle"), format!("\n{line}\n"));
            let error = discover_build(&project).unwrap_err().message;
            assert!(
                error.contains("invalid project name") && error.contains("settings.gradle:2"),
                "{line}: {error}"
            );
        }
    }
    for line in [
        "rootProject.name = 'a:b'",
        "include ':'",
        "include ':a::b'",
        "include 'a:'",
    ] {
        put(&project.join("settings.gradle"), line);
        assert!(discover_build(&project)
            .unwrap_err()
            .message
            .contains("invalid project name"));
    }
    for line in [
        "rootProject.name = '",
        "include 'valid', '",
        "include('valid' + item)",
    ] {
        put(&project.join("settings.gradle"), line);
        assert!(discover_build(&project)
            .unwrap_err()
            .message
            .contains("settings.gradle:1"));
    }

    fs::create_dir_all(project.join("group/child")).unwrap();
    fs::create_dir(project.join("sibling")).unwrap();
    put(
        &project.join("settings.gradle"),
        "rootProject.name = 'valid.demo'\ninclude('group:child', ':sibling',)\n",
    );
    let build = discover_build(&project).unwrap();
    assert_eq!(build.project(":group:child").unwrap().name, "child");
    assert!(build.project(":sibling").is_some());
}

#[cfg(windows)]
#[test]
fn rejects_project_directory_alias_on_case_insensitive_filesystems() {
    let fixture = Fixture::new();
    let project = fixture.project("include('child', ':CHILD')\n");
    fs::create_dir(project.join("child")).unwrap();
    if project.join("CHILD").is_dir() {
        let error = discover_build(&project).unwrap_err();
        assert!(
            error.message.contains("shares a project directory"),
            "{error}"
        );
    }
}

#[test]
fn builds_and_cleans_a_nested_project() {
    let fixture = Fixture::new();
    let project = fixture.project("include ':parent', ':parent:child'\n");
    let child = project.join("parent/child");
    put(&child.join("build.gradle"), JAVA);
    put(&child.join("src/main/resources/message.txt"), "input");
    let output = child.join("build/resources/main/message.txt");
    let build = discover_build(&project).unwrap();

    execute(&build, ":parent:child:processResources", false).unwrap();
    assert_eq!(fs::read(output).unwrap(), b"input");
    execute(&build, ":parent:child:clean", false).unwrap();
    assert!(!child.join("build").exists());
}

#[test]
fn refuses_to_build_or_clean_over_a_declared_project() {
    let fixture = Fixture::new();
    let project = fixture.project("include ':build:nested'\n");
    let child = project.join("build/nested/sentinel");
    put(&child, SENTINEL);
    let build = discover_build(&project).unwrap();
    for task in ["processResources", "clean"] {
        let error = execute(&build, task, false).unwrap_err();
        assert!(
            error
                .message
                .contains("overlaps declared project :build:nested"),
            "{error}"
        );
        assert_eq!(fs::read(&child).unwrap(), SENTINEL);
    }
}

#[cfg(unix)]
fn link_dir(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
fn link_dir(target: &Path, link: &Path) {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    let output = Command::new("cmd.exe")
        .args(["/d", "/c"])
        .raw_arg(r#"mklink /J "%REGRADLE_TEST_LINK%" "%REGRADLE_TEST_TARGET%""#)
        .env("REGRADLE_TEST_LINK", link)
        .env("REGRADLE_TEST_TARGET", target)
        .output()
        .unwrap();
    assert!(output.status.success(), "create junction: {output:?}");
}

#[cfg(unix)]
fn link_file(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).unwrap();
    true
}

#[cfg(windows)]
fn link_file(target: &Path, link: &Path) -> bool {
    const ERROR_PRIVILEGE_NOT_HELD: i32 = 1314;
    match std::os::windows::fs::symlink_file(target, link) {
        Ok(()) => true,
        Err(error) if error.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD) => {
            eprintln!("skipped file symlink case: {error}");
            false
        }
        Err(error) => panic!("create symbolic link {}: {error}", link.display()),
    }
}

#[cfg(any(unix, windows))]
#[test]
fn rejects_source_directory_and_file_links_without_touching_outside() {
    for (task, source_relative, is_file) in [
        ("compileJava", "src/main/java", false),
        ("processResources", "src/main/resources", false),
        ("compileJava", "src/main/java/Linked.java", true),
        ("processResources", "src/main/resources/linked.txt", true),
    ] {
        let fixture = Fixture::new();
        let project = fixture.project("rootProject.name = 'demo'");
        let outside = fixture.0.join("source-outside");
        let sentinel = outside.join("sentinel");
        put(&sentinel, SENTINEL);
        let source = project.join(source_relative);
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        if is_file {
            if !link_file(&sentinel, &source) {
                continue;
            }
        } else {
            link_dir(&outside, &source);
        }
        let build = discover_build(&project).unwrap();
        let error = execute(&build, task, false).unwrap_err();
        assert!(
            error.message.contains("symbolic link or reparse point"),
            "{task} {source_relative}: {error}"
        );
        assert_eq!(fs::read(&sentinel).unwrap(), SENTINEL);
    }
}

#[cfg(any(unix, windows))]
#[test]
fn rejects_linked_build_scripts() {
    let fixture = Fixture::new();
    let project = fixture.project("rootProject.name = 'demo'");
    let outside = fixture.0.join("outside");
    let outside_settings = outside.join("settings.gradle");
    let outside_build = outside.join("build.gradle");
    put(&outside_settings, "rootProject.name = 'outside'");
    put(&outside_build, JAVA);

    fs::remove_file(project.join("settings.gradle")).unwrap();
    if !link_file(&outside_settings, &project.join("settings.gradle")) {
        return;
    }
    let error = discover_build(&project).unwrap_err();
    assert!(
        error.message.contains("symbolic link or reparse point"),
        "{error}"
    );

    fs::remove_file(project.join("settings.gradle")).unwrap();
    put(
        &project.join("settings.gradle"),
        "rootProject.name = 'demo'",
    );
    fs::remove_file(project.join("build.gradle")).unwrap();
    if !link_file(&outside_build, &project.join("build.gradle")) {
        return;
    }
    let error = discover_build(&project).unwrap_err();
    assert!(
        error.message.contains("symbolic link or reparse point"),
        "{error}"
    );
}

#[cfg(any(unix, windows))]
#[test]
fn rejects_linked_project_root_and_include_ancestor() {
    let fixture = Fixture::new();
    let project = fixture.project("include ':parent:child'\n");
    let alias = fixture.0.join("alias");
    link_dir(&project, &alias);
    let error = discover_build(alias.join(".")).unwrap_err();
    assert!(
        error.message.contains("symbolic link or reparse point"),
        "{error}"
    );

    let outside = fixture.0.join("outside");
    let sentinel = outside.join("child/sentinel");
    put(&sentinel, SENTINEL);
    link_dir(&outside, &project.join("parent"));
    let error = discover_build(&project).unwrap_err();
    assert!(
        error.message.contains("symbolic link or reparse point"),
        "{error}"
    );
    assert_eq!(fs::read(sentinel).unwrap(), SENTINEL);
}

#[cfg(any(unix, windows))]
#[test]
fn rejects_links_in_output_ancestors_and_existing_entries() {
    for (task, location) in [
        ("clean", "build"),
        ("clean", "build/deep/child"),
        ("processResources", "build/resources"),
        ("processResources", "build/resources/main/deep"),
        ("compileJava", "build/classes/java/main/deep"),
        ("jar", "build/libs"),
    ] {
        if task == "jar" && detect_jdk(None).is_err() {
            eprintln!("skipped JAR output case: a JDK is required");
            continue;
        }
        let fixture = Fixture::new();
        let project = fixture.project("rootProject.name = 'demo'");
        let outside = fixture.0.join("outside");
        let sentinel = outside.join("sentinel");
        put(&sentinel, SENTINEL);
        put(&project.join("src/main/resources/ordinary.txt"), "input");
        put(
            &project.join("src/main/java/Hello.java"),
            "class Hello {}\n",
        );
        let build = discover_build(&project).unwrap();
        let link = project.join(location);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        link_dir(&outside, &link);
        let error = execute(&build, task, false).unwrap_err();
        assert!(
            error.message.contains("symbolic link or reparse point"),
            "{task} {location}: {error}"
        );
        assert_eq!(fs::read(&sentinel).unwrap(), SENTINEL);
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
        assert!(link.is_dir());
        if task != "jar" {
            assert!(!project.join("build/resources/main/ordinary.txt").exists());
        }
    }
}

#[cfg(unix)]
#[test]
fn rejects_dangling_output_file_link() {
    let fixture = Fixture::new();
    let project = fixture.project("rootProject.name = 'demo'");
    put(&project.join("src/main/resources/message.txt"), "input");
    let destination = project.join("build/resources/main/message.txt");
    fs::create_dir_all(destination.parent().unwrap()).unwrap();
    let missing = fixture.0.join("must-stay-missing");
    std::os::unix::fs::symlink(&missing, destination).unwrap();
    let build = discover_build(&project).unwrap();
    let error = execute(&build, "processResources", false).unwrap_err();
    assert!(
        error.message.contains("symbolic link or reparse point"),
        "{error}"
    );
    assert!(!missing.exists());
}

fn hard_link(target: &Path, link: &Path) {
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    fs::hard_link(target, link).unwrap();
}

#[cfg(windows)]
#[test]
fn resource_publish_rolls_back_when_later_output_is_locked() {
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_SHARE_READ: u32 = 0x00000001;
    const FILE_SHARE_WRITE: u32 = 0x00000002;
    let fixture = Fixture::new();
    let project = fixture.project("rootProject.name = 'demo'");
    let source = project.join("src/main/resources");
    let output = project.join("build/resources/main");
    put(&source.join("alpha.txt"), "second alpha");
    put(&source.join("zeta.txt"), "second zeta");
    put(&output.join("alpha.txt"), "first alpha");
    put(&output.join("zeta.txt"), "first zeta");
    let build = discover_build(&project).unwrap();
    let locked = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(output.join("zeta.txt"))
        .unwrap();

    let error = execute(&build, "processResources", false).unwrap_err();
    assert!(error.message.contains("stage old output"), "{error}");
    assert_eq!(fs::read(output.join("alpha.txt")).unwrap(), b"first alpha");
    assert_eq!(fs::read(output.join("zeta.txt")).unwrap(), b"first zeta");
    drop(locked);
}

#[test]
fn resource_publish_preserves_hard_link_target() {
    let fixture = Fixture::new();
    let project = fixture.project("rootProject.name = 'demo'");
    let sentinel = fixture.0.join("sentinel");
    let output = project.join("build/resources/main/message.txt");
    put(&sentinel, SENTINEL);
    put(&project.join("src/main/resources/message.txt"), "input");
    hard_link(&sentinel, &output);
    let build = discover_build(&project).unwrap();

    execute(&build, "processResources", false).unwrap();
    assert_eq!(fs::read(output).unwrap(), b"input");
    assert_eq!(fs::read(sentinel).unwrap(), SENTINEL);
}

#[test]
fn javac_and_jar_preserve_hard_link_targets_and_old_outputs_on_failure() {
    if detect_jdk(None).is_err() {
        eprintln!("skipped: a JDK is required to exercise javac and jar");
        return;
    }
    let fixture = Fixture::new();
    let project = fixture.project("rootProject.name = 'demo'");
    let sentinel = fixture.0.join("sentinel");
    let source = project.join("src/main/java/example/Hello.java");
    let class = project.join("build/classes/java/main/example/Hello.class");
    let jar = project.join("build/libs/demo.jar");
    put(&sentinel, SENTINEL);
    hard_link(&sentinel, &class);
    hard_link(&sentinel, &jar);
    put(&source, "this is not a Java class\n");
    let build = discover_build(&project).unwrap();

    let error = execute(&build, "compileJava", false).unwrap_err();
    assert!(error.message.contains("javac failed"), "{error}");
    assert_eq!(fs::read(&class).unwrap(), SENTINEL);
    assert_eq!(fs::read(&jar).unwrap(), SENTINEL);
    assert_eq!(fs::read(&sentinel).unwrap(), SENTINEL);

    put(&source, "package example; public class Hello {}\n");
    execute(&build, "jar", false).unwrap();
    assert!(fs::read(class)
        .unwrap()
        .starts_with(&[0xca, 0xfe, 0xba, 0xbe]));
    let jar_bytes = fs::read(&jar).unwrap();
    assert!(jar_bytes.starts_with(b"PK"));
    assert_eq!(fs::read(&sentinel).unwrap(), SENTINEL);

    let resources = project.join("build/resources/main");
    let outside = fixture.0.join("jar-input-outside");
    put(&outside.join("sentinel"), SENTINEL);
    fs::create_dir_all(&resources).unwrap();
    fs::remove_dir_all(&resources).unwrap();
    link_dir(&outside, &resources);
    let error = execute(&build, "jar", false).unwrap_err();
    assert!(
        error.message.contains("symbolic link or reparse point"),
        "{error}"
    );
    assert_eq!(fs::read(&jar).unwrap(), jar_bytes);
    assert_eq!(fs::read(outside.join("sentinel")).unwrap(), SENTINEL);
}
