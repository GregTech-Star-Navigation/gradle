use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Coordinate {
    pub group: String,
    pub artifact: String,
    pub version: String,
}

impl Coordinate {
    pub fn new(
        group: impl Into<String>,
        artifact: impl Into<String>,
        version: impl Into<String>,
    ) -> Result<Self, MavenError> {
        let coordinate = Self {
            group: group.into(),
            artifact: artifact.into(),
            version: version.into(),
        };
        coordinate.validate()?;
        Ok(coordinate)
    }

    fn validate(&self) -> Result<(), MavenError> {
        if self.group.trim().is_empty()
            || self.artifact.trim().is_empty()
            || self.version.trim().is_empty()
            || self.group.contains('/')
            || self.artifact.contains('/')
            || self.version.contains('/')
            || self.version.contains("${")
        {
            return Err(MavenError::new(format!(
                "invalid Maven coordinate {}:{}:{}",
                self.group, self.artifact, self.version
            )));
        }
        Ok(())
    }

    pub fn relative_path(&self) -> PathBuf {
        PathBuf::from(self.group.replace('.', "/"))
            .join(&self.artifact)
            .join(&self.version)
    }

    pub fn jar_name(&self) -> String {
        format!("{}-{}.jar", self.artifact, self.version)
    }

    pub fn pom_name(&self) -> String {
        format!("{}-{}.pom", self.artifact, self.version)
    }
}

impl fmt::Display for Coordinate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}:{}:{}",
            self.group, self.artifact, self.version
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedArtifact {
    pub coordinate: Coordinate,
    pub jar_path: PathBuf,
    pub pom_path: PathBuf,
    pub jar_size: u64,
    pub jar_modified: Option<SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MavenError {
    pub message: String,
}

impl MavenError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for MavenError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for MavenError {}

pub fn parse_coordinate(value: &str) -> Result<Coordinate, MavenError> {
    let value = value.trim();
    let mut parts = value.split(':');
    let group = parts.next().unwrap_or_default();
    let artifact = parts.next().unwrap_or_default();
    let version = parts.next().unwrap_or_default();
    if parts.next().is_some() || group.is_empty() || artifact.is_empty() || version.is_empty() {
        return Err(MavenError::new(format!(
            "Maven dependency must use group:artifact:version, got {value:?}"
        )));
    }
    Coordinate::new(group, artifact, version)
}

pub fn default_repository() -> Option<PathBuf> {
    env::var_os("GRADLE_RS_MAVEN_REPO")
        .or_else(|| env::var_os("MAVEN_LOCAL_REPOSITORY"))
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("HOME")
                .or_else(|| env::var_os("USERPROFILE"))
                .map(|home| PathBuf::from(home).join(".m2/repository"))
        })
}

pub fn parse_repositories(
    script: &str,
    project_dir: &Path,
    fallback: Option<&Path>,
) -> Result<Vec<PathBuf>, MavenError> {
    let mut repositories = Vec::new();
    let mut found_declaration = false;
    let mut offset = 0;
    while let Some(index) = script[offset..].find("mavenLocal()") {
        found_declaration = true;
        let path = fallback
            .map(Path::to_path_buf)
            .or_else(default_repository)
            .ok_or_else(|| {
                MavenError::new(
                    "mavenLocal() requires GRADLE_RS_MAVEN_REPO, MAVEN_LOCAL_REPOSITORY, HOME, or USERPROFILE",
                )
            })?;
        repositories.push(path);
        offset += index + "mavenLocal()".len();
    }

    offset = 0;
    while let Some(index) = script[offset..].find("maven {") {
        found_declaration = true;
        let start = offset + index;
        let end = script[start..]
            .find('}')
            .map(|value| start + value)
            .unwrap_or(script.len());
        let block = &script[start..end];
        let url = quoted_after(block, "url")?.ok_or_else(|| {
            MavenError::new("maven repository requires a static url = uri(\"...\")")
        })?;
        repositories.push(repository_path(&url, project_dir)?);
        offset = end.saturating_add(1);
    }

    if script.contains("mavenCentral") || script.contains("google()") {
        return Err(MavenError::new(
            "remote Maven repositories are not supported in strict offline mode; use mavenLocal() or a local file URL",
        ));
    }
    if !found_declaration {
        if let Some(path) = fallback.map(Path::to_path_buf).or_else(default_repository) {
            repositories.push(path);
        }
    }
    repositories.sort();
    repositories.dedup();
    Ok(repositories)
}

pub fn parse_dependencies(script: &str) -> Result<Vec<Coordinate>, MavenError> {
    let mut dependencies = Vec::new();
    for line in script.lines() {
        let line = line.split_once("//").map(|(head, _)| head).unwrap_or(line);
        let line = line.trim();
        let is_maven_declaration = line.starts_with("implementation") || line.starts_with("api");
        if !is_maven_declaration || line.contains("project(") {
            continue;
        }
        let value = quoted_values(line).into_iter().next().ok_or_else(|| {
            MavenError::new(format!(
                "Maven dependency declaration must contain a static coordinate: {line}"
            ))
        })?;
        dependencies.push(parse_coordinate(&value)?);
    }
    dependencies.sort();
    dependencies.dedup();
    Ok(dependencies)
}

pub fn parse_project_dependencies(script: &str) -> Vec<String> {
    let mut dependencies = Vec::new();
    for line in script.lines() {
        let line = line.split_once("//").map(|(head, _)| head).unwrap_or(line);
        if !(line.contains("implementation") || line.contains("api")) || !line.contains("project(")
        {
            continue;
        }
        for value in quoted_values(line) {
            if value.starts_with(':') {
                dependencies.push(value);
                break;
            }
        }
    }
    dependencies.sort();
    dependencies.dedup();
    dependencies
}

pub struct MavenResolver {
    repositories: Vec<PathBuf>,
}

impl MavenResolver {
    pub fn new(repositories: Vec<PathBuf>) -> Self {
        Self { repositories }
    }

    pub fn resolve(&self, roots: &[Coordinate]) -> Result<Vec<ResolvedArtifact>, MavenError> {
        let mut resolved = BTreeMap::new();
        let mut visiting = BTreeSet::new();
        for coordinate in roots {
            self.resolve_one(coordinate, &mut visiting, &mut resolved)?;
        }
        Ok(resolved.into_values().collect())
    }

    fn resolve_one(
        &self,
        coordinate: &Coordinate,
        visiting: &mut BTreeSet<Coordinate>,
        resolved: &mut BTreeMap<Coordinate, ResolvedArtifact>,
    ) -> Result<(), MavenError> {
        if resolved.contains_key(coordinate) {
            return Ok(());
        }
        if !visiting.insert(coordinate.clone()) {
            return Err(MavenError::new(format!(
                "Maven dependency cycle detected at {coordinate}"
            )));
        }
        let (jar_path, pom_path) = self.find_artifact(coordinate)?;
        let pom = fs::read_to_string(&pom_path).map_err(|error| {
            MavenError::new(format!("read Maven POM {}: {error}", pom_path.display()))
        })?;
        for dependency in parse_pom_dependencies(&pom)? {
            self.resolve_one(&dependency, visiting, resolved)?;
        }
        let metadata = fs::metadata(&jar_path).map_err(|error| {
            MavenError::new(format!(
                "stat Maven artifact {}: {error}",
                jar_path.display()
            ))
        })?;
        resolved.insert(
            coordinate.clone(),
            ResolvedArtifact {
                coordinate: coordinate.clone(),
                jar_path,
                pom_path,
                jar_size: metadata.len(),
                jar_modified: metadata.modified().ok(),
            },
        );
        visiting.remove(coordinate);
        Ok(())
    }

    fn find_artifact(&self, coordinate: &Coordinate) -> Result<(PathBuf, PathBuf), MavenError> {
        let mut searched = Vec::new();
        for repository in &self.repositories {
            let directory = repository.join(coordinate.relative_path());
            let jar = directory.join(coordinate.jar_name());
            let pom = directory.join(coordinate.pom_name());
            if jar.is_file() && pom.is_file() {
                return Ok((jar, pom));
            }
            searched.push(directory.display().to_string());
        }
        let searched = if searched.is_empty() {
            "no local Maven repositories configured".to_owned()
        } else {
            searched.join(", ")
        };
        Err(MavenError::new(format!(
            "offline Maven dependency {coordinate} is missing (searched {searched})"
        )))
    }
}

fn parse_pom_dependencies(text: &str) -> Result<Vec<Coordinate>, MavenError> {
    let mut stack: Vec<String> = Vec::new();
    let mut current: Option<PomDependency> = None;
    let mut dependencies = Vec::new();
    let mut position = 0;
    while let Some(relative) = text[position..].find('<') {
        let open = position + relative;
        let text_value = xml_unescape(text[position..open].trim());
        if let (Some(dependency), Some(field)) = (current.as_mut(), stack.last()) {
            if !text_value.is_empty()
                && matches!(
                    field.as_str(),
                    "groupId" | "artifactId" | "version" | "scope" | "optional"
                )
                && !stack.iter().any(|item| item == "exclusions")
            {
                match field.as_str() {
                    "groupId" => dependency.group = Some(text_value),
                    "artifactId" => dependency.artifact = Some(text_value),
                    "version" => dependency.version = Some(text_value),
                    "scope" => dependency.scope = Some(text_value),
                    "optional" => dependency.optional = Some(text_value),
                    _ => {}
                }
            }
        }
        let close = text[open..]
            .find('>')
            .map(|value| open + value)
            .ok_or_else(|| MavenError::new("malformed Maven POM: unterminated tag"))?;
        let raw_tag = text[open + 1..close].trim();
        if raw_tag.starts_with('?') || raw_tag.starts_with('!') {
            position = close + 1;
            continue;
        }
        if let Some(name) = raw_tag.strip_prefix('/') {
            let name = name.trim();
            if name == "dependency" {
                if let Some(dependency) = current.take() {
                    if let (Some(group), Some(artifact), Some(version)) =
                        (dependency.group, dependency.artifact, dependency.version)
                    {
                        let scope = dependency.scope.as_deref().unwrap_or("compile");
                        let optional = dependency.optional.as_deref() == Some("true");
                        if !optional
                            && matches!(scope, "compile" | "runtime")
                            && !stack.iter().any(|item| {
                                item == "profile"
                                    || item == "dependencyManagement"
                                    || item == "exclusions"
                            })
                        {
                            dependencies.push(Coordinate::new(group, artifact, version)?);
                        }
                    } else if !stack.iter().any(|item| {
                        item == "profile" || item == "dependencyManagement" || item == "exclusions"
                    }) {
                        return Err(MavenError::new(
                            "unsupported Maven POM dependency: groupId, artifactId, and version must be explicit",
                        ));
                    }
                }
            }
            if stack.last().map(String::as_str) == Some(name) {
                stack.pop();
            }
        } else {
            let self_closing = raw_tag.ends_with('/');
            let name = raw_tag
                .trim_end_matches('/')
                .split_whitespace()
                .next()
                .unwrap_or_default();
            if name == "dependency"
                && stack.iter().any(|item| item == "dependencies")
                && !stack.iter().any(|item| {
                    item == "dependencyManagement" || item == "profile" || item == "exclusions"
                })
            {
                current = Some(PomDependency::default());
            }
            if !self_closing && !name.is_empty() {
                stack.push(name.to_owned());
            }
        }
        position = close + 1;
    }
    dependencies.sort();
    dependencies.dedup();
    Ok(dependencies)
}

#[derive(Default)]
struct PomDependency {
    group: Option<String>,
    artifact: Option<String>,
    version: Option<String>,
    scope: Option<String>,
    optional: Option<String>,
}

fn quoted_after(text: &str, key: &str) -> Result<Option<String>, MavenError> {
    let Some(index) = text.find(key) else {
        return Ok(None);
    };
    Ok(quoted_values(&text[index..]).into_iter().next())
}

fn quoted_values(text: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut quote = None;
    let mut start = 0;
    for (index, character) in text.char_indices() {
        match (quote, character) {
            (None, '\'') | (None, '"') => {
                quote = Some(character);
                start = index + character.len_utf8();
            }
            (Some(expected), value) if expected == value => {
                values.push(text[start..index].to_owned());
                quote = None;
            }
            _ => {}
        }
    }
    values
}

fn repository_path(value: &str, project_dir: &Path) -> Result<PathBuf, MavenError> {
    let value = value.trim();
    if value.starts_with("http://") || value.starts_with("https://") {
        return Err(MavenError::new(format!(
            "remote Maven repository {value:?} is not supported in strict offline mode"
        )));
    }
    let value = value.strip_prefix("file://").unwrap_or(value);
    let value = if let Some(suffix) = value.strip_prefix("~/") {
        let home = env::var_os("HOME")
            .or_else(|| env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .ok_or_else(|| {
                MavenError::new("~ Maven repository path requires HOME or USERPROFILE")
            })?;
        home.join(suffix).display().to_string()
    } else {
        value.to_owned()
    };
    let path = PathBuf::from(value);
    Ok(if path.is_absolute() {
        path
    } else {
        project_dir.join(path)
    })
}

fn xml_unescape(value: &str) -> String {
    value
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn parses_maven_coordinates() {
        assert_eq!(
            parse_coordinate("org.example:widget:1.2").unwrap().group,
            "org.example"
        );
        assert!(parse_coordinate("org.example:widget").is_err());
    }

    #[test]
    fn parses_groovy_dependency_forms() {
        let dependencies = parse_dependencies(
            "dependencies {\n implementation(\"org.example:one:1\")\n api 'org.example:two:2'\n }",
        )
        .unwrap();
        assert_eq!(dependencies.len(), 2);
        assert_eq!(dependencies[0].to_string(), "org.example:one:1");
        assert_eq!(dependencies[1].to_string(), "org.example:two:2");
    }

    #[test]
    fn resolves_pom_transitive_dependencies_offline() {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = env::temp_dir().join(format!("gradle-rs-maven-{id}"));
        let repo = root.join("repository");
        let parent = repo.join("org/example/parent/1");
        let child = repo.join("org/example/child/1");
        fs::create_dir_all(&parent).unwrap();
        fs::create_dir_all(&child).unwrap();
        fs::write(parent.join("parent-1.jar"), b"jar").unwrap();
        fs::write(child.join("child-1.jar"), b"jar").unwrap();
        fs::write(
            parent.join("parent-1.pom"),
            "<project><dependencies><dependency><groupId>org.example</groupId><artifactId>child</artifactId><version>1</version></dependency></dependencies></project>",
        )
        .unwrap();
        fs::write(child.join("child-1.pom"), "<project/>").unwrap();
        let resolved = MavenResolver::new(vec![repo])
            .resolve(&[parse_coordinate("org.example:parent:1").unwrap()])
            .unwrap();
        assert_eq!(resolved.len(), 2);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_dependencies_have_offline_diagnostic() {
        let error = MavenResolver::new(Vec::new())
            .resolve(&[parse_coordinate("org.example:missing:1").unwrap()])
            .unwrap_err();
        assert!(error.message.contains("offline Maven dependency"));
    }
}
