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
            || self.group.contains("${")
            || self.artifact.contains("${")
            || self.version.contains("${")
            || is_dynamic_version(&self.version)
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
    pub jar_path: Option<PathBuf>,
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
    let script = strip_comments(script);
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
    let script = strip_comments(script);
    let mut dependencies = Vec::new();
    for line in script.lines() {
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
    let script = strip_comments(script);
    let mut dependencies = Vec::new();
    for line in script.lines() {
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

/// Remove Groovy/Kotlin comments while preserving quoted strings and line numbers.
pub fn strip_comments(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut quote = None;
    let mut line_comment = false;
    let mut block_comment = false;
    while let Some(current) = chars.next() {
        let next = chars.peek().copied();
        if line_comment {
            if current == '\n' {
                line_comment = false;
                output.push('\n');
            } else if current == '\r' {
                output.push('\r');
            } else {
                output.push(' ');
            }
            continue;
        }
        if block_comment {
            if current == '*' && next == Some('/') {
                chars.next();
                output.push(' ');
                output.push(' ');
                block_comment = false;
            } else {
                output.push(if current == '\n' || current == '\r' {
                    current
                } else {
                    ' '
                });
            }
            continue;
        }
        if let Some(expected) = quote {
            output.push(current);
            if current == '\\' {
                if let Some(escaped) = chars.next() {
                    output.push(escaped);
                }
            } else if current == expected {
                quote = None;
            }
            continue;
        }
        match (current, next) {
            ('/', Some('/')) => {
                chars.next();
                output.push(' ');
                output.push(' ');
                line_comment = true;
            }
            ('/', Some('*')) => {
                chars.next();
                output.push(' ');
                output.push(' ');
                block_comment = true;
            }
            ('\'', _) | ('"', _) => {
                quote = Some(current);
                output.push(current);
            }
            _ => output.push(current),
        }
    }
    output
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
        let mut pom_cache = BTreeMap::new();
        for coordinate in roots {
            self.resolve_one(
                coordinate,
                false,
                &mut visiting,
                &mut resolved,
                &mut pom_cache,
            )?;
        }
        Ok(resolved.into_values().collect())
    }

    fn resolve_one(
        &self,
        coordinate: &Coordinate,
        force_pom: bool,
        visiting: &mut BTreeSet<Coordinate>,
        resolved: &mut BTreeMap<Coordinate, ResolvedArtifact>,
        pom_cache: &mut BTreeMap<Coordinate, EffectivePom>,
    ) -> Result<(), MavenError> {
        if resolved.contains_key(coordinate) {
            return Ok(());
        }
        if !visiting.insert(coordinate.clone()) {
            return Err(MavenError::new(format!(
                "Maven dependency cycle detected at {coordinate}"
            )));
        }
        let effective = self.effective_pom(coordinate, pom_cache, &mut BTreeSet::new())?;
        for dependency in &effective.dependencies {
            self.resolve_one(
                &dependency.coordinate,
                dependency.is_pom,
                visiting,
                resolved,
                pom_cache,
            )?;
        }
        let pom_path = effective.pom_path.clone();
        let is_pom = force_pom || effective.packaging == "pom";
        let (jar_path, jar_size, jar_modified) = if is_pom {
            (None, 0, None)
        } else {
            let jar_path = self.find_jar(coordinate)?;
            let metadata = fs::metadata(&jar_path).map_err(|error| {
                MavenError::new(format!(
                    "stat Maven artifact {}: {error}",
                    jar_path.display()
                ))
            })?;
            (Some(jar_path), metadata.len(), metadata.modified().ok())
        };
        resolved.insert(
            coordinate.clone(),
            ResolvedArtifact {
                coordinate: coordinate.clone(),
                jar_path,
                pom_path,
                jar_size,
                jar_modified,
            },
        );
        visiting.remove(coordinate);
        Ok(())
    }

    fn effective_pom(
        &self,
        coordinate: &Coordinate,
        cache: &mut BTreeMap<Coordinate, EffectivePom>,
        visiting: &mut BTreeSet<Coordinate>,
    ) -> Result<EffectivePom, MavenError> {
        if let Some(pom) = cache.get(coordinate) {
            return Ok(pom.clone());
        }
        if !visiting.insert(coordinate.clone()) {
            return Err(MavenError::new(format!(
                "Maven POM parent/import cycle detected at {coordinate}"
            )));
        }
        let pom_path = self.find_pom(coordinate)?;
        let text = fs::read_to_string(&pom_path).map_err(|error| {
            MavenError::new(format!("read Maven POM {}: {error}", pom_path.display()))
        })?;
        let raw = parse_pom(&text)?;

        let mut seed_properties = raw.properties.clone();
        seed_properties.insert("project.groupId".to_owned(), coordinate.group.clone());
        seed_properties.insert("project.artifactId".to_owned(), coordinate.artifact.clone());
        seed_properties.insert("project.version".to_owned(), coordinate.version.clone());
        seed_properties.insert("pom.groupId".to_owned(), coordinate.group.clone());
        seed_properties.insert("pom.artifactId".to_owned(), coordinate.artifact.clone());
        seed_properties.insert("pom.version".to_owned(), coordinate.version.clone());
        resolve_known_properties(&mut seed_properties);

        let parent = if let Some(parent_ref) = &raw.parent {
            let group = resolve_required(
                parent_ref.group.as_deref(),
                "parent groupId",
                &seed_properties,
            )?;
            let version = resolve_required(
                parent_ref.version.as_deref(),
                "parent version",
                &seed_properties,
            )?;
            let parent_coordinate = Coordinate::new(
                group,
                resolve_required(
                    parent_ref.artifact.as_deref(),
                    "parent artifactId",
                    &seed_properties,
                )?,
                version,
            )?;
            Some(self.effective_pom(&parent_coordinate, cache, visiting)?)
        } else {
            None
        };

        let mut properties = parent
            .as_ref()
            .map(|value| value.properties.clone())
            .unwrap_or_default();
        properties.extend(raw.properties.clone());
        if let Some(parent) = &parent {
            properties.insert("parent.groupId".to_owned(), parent.group.clone());
            properties.insert("parent.artifactId".to_owned(), parent.artifact.clone());
            properties.insert("parent.version".to_owned(), parent.version.clone());
        }
        properties.insert("project.groupId".to_owned(), coordinate.group.clone());
        properties.insert("project.artifactId".to_owned(), coordinate.artifact.clone());
        properties.insert("project.version".to_owned(), coordinate.version.clone());
        properties.insert("pom.groupId".to_owned(), coordinate.group.clone());
        properties.insert("pom.artifactId".to_owned(), coordinate.artifact.clone());
        properties.insert("pom.version".to_owned(), coordinate.version.clone());
        resolve_known_properties(&mut properties);

        let group = resolve_required(
            raw.group
                .as_deref()
                .or_else(|| parent.as_ref().map(|p| p.group.as_str())),
            "project groupId",
            &properties,
        )?;
        let artifact = resolve_required(
            raw.artifact
                .as_deref()
                .or_else(|| Some(coordinate.artifact.as_str())),
            "project artifactId",
            &properties,
        )?;
        let version = resolve_required(
            raw.version
                .as_deref()
                .or_else(|| parent.as_ref().map(|p| p.version.as_str()))
                .or_else(|| Some(coordinate.version.as_str())),
            "project version",
            &properties,
        )?;
        if group != coordinate.group
            || artifact != coordinate.artifact
            || version != coordinate.version
        {
            return Err(MavenError::new(format!(
                "Maven POM {} coordinates do not match requested {coordinate}",
                pom_path.display()
            )));
        }
        properties.insert("project.groupId".to_owned(), group.clone());
        properties.insert("project.artifactId".to_owned(), artifact.clone());
        properties.insert("project.version".to_owned(), version.clone());
        properties.insert("pom.groupId".to_owned(), group.clone());
        properties.insert("pom.artifactId".to_owned(), artifact.clone());
        properties.insert("pom.version".to_owned(), version.clone());
        resolve_known_properties(&mut properties);

        let mut managed = parent
            .as_ref()
            .map(|value| value.managed.clone())
            .unwrap_or_default();
        let mut imports = Vec::new();
        for dependency in &raw.dependency_management {
            let managed_dependency = resolve_managed_dependency(dependency, &properties, &managed)?;
            if managed_dependency.is_pom && managed_dependency.is_import {
                imports.push(managed_dependency.coordinate.clone());
            }
            managed.insert(managed_dependency.key(), managed_dependency);
        }
        for import in imports {
            let imported = self.effective_pom(&import, cache, visiting)?;
            for (key, value) in imported.managed {
                managed.entry(key).or_insert(value);
            }
        }

        let mut dependencies = parent
            .as_ref()
            .map(|value| value.dependencies.clone())
            .unwrap_or_default();
        for dependency in &raw.dependency_management {
            let managed_dependency = managed
                .get(&dependency_key(dependency, &properties)?)
                .expect("dependencyManagement entry was inserted")
                .clone();
            if managed_dependency.is_pom && managed_dependency.is_import {
                dependencies.push(ResolvedPomDependency {
                    coordinate: managed_dependency.coordinate,
                    is_pom: true,
                });
            }
        }
        for dependency in &raw.dependencies {
            if let Some(resolved_dependency) =
                resolve_dependency(dependency, &properties, &managed)?
            {
                dependencies.push(resolved_dependency);
            }
        }
        dependencies.sort_by(|left, right| left.coordinate.cmp(&right.coordinate));
        dependencies.dedup();
        let packaging = interpolate(raw.packaging.as_deref().unwrap_or("jar"), &properties)
            .map_err(|error| {
                MavenError::new(format!("Maven packaging for {coordinate}: {error}"))
            })?;
        let effective = EffectivePom {
            group,
            artifact,
            version,
            packaging,
            properties,
            managed,
            dependencies,
            pom_path,
        };
        visiting.remove(coordinate);
        cache.insert(coordinate.clone(), effective.clone());
        Ok(effective)
    }

    fn find_pom(&self, coordinate: &Coordinate) -> Result<PathBuf, MavenError> {
        let mut searched = Vec::new();
        for repository in &self.repositories {
            let directory = repository.join(coordinate.relative_path());
            let pom = directory.join(coordinate.pom_name());
            if pom.is_file() {
                return Ok(pom);
            }
            searched.push(directory.display().to_string());
        }
        let searched = if searched.is_empty() {
            "no local Maven repositories configured".to_owned()
        } else {
            searched.join(", ")
        };
        Err(MavenError::new(format!(
            "offline Maven POM {coordinate} is missing (searched {searched})"
        )))
    }

    fn find_jar(&self, coordinate: &Coordinate) -> Result<PathBuf, MavenError> {
        let mut searched = Vec::new();
        for repository in &self.repositories {
            let directory = repository.join(coordinate.relative_path());
            let jar = directory.join(coordinate.jar_name());
            if jar.is_file() {
                return Ok(jar);
            }
            searched.push(directory.display().to_string());
        }
        let searched = if searched.is_empty() {
            "no local Maven repositories configured".to_owned()
        } else {
            searched.join(", ")
        };
        Err(MavenError::new(format!(
            "offline Maven artifact {coordinate} is missing JAR (searched {searched})"
        )))
    }
}

#[derive(Debug, Clone)]
struct EffectivePom {
    group: String,
    artifact: String,
    version: String,
    packaging: String,
    properties: BTreeMap<String, String>,
    managed: BTreeMap<(String, String), ManagedDependency>,
    dependencies: Vec<ResolvedPomDependency>,
    pom_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ResolvedPomDependency {
    coordinate: Coordinate,
    is_pom: bool,
}

#[derive(Debug, Clone)]
struct ManagedDependency {
    coordinate: Coordinate,
    is_pom: bool,
    is_import: bool,
}

impl ManagedDependency {
    fn key(&self) -> (String, String) {
        (
            self.coordinate.group.clone(),
            self.coordinate.artifact.clone(),
        )
    }
}

#[derive(Debug, Default)]
struct PomModel {
    group: Option<String>,
    artifact: Option<String>,
    version: Option<String>,
    packaging: Option<String>,
    properties: BTreeMap<String, String>,
    parent: Option<PomParent>,
    dependencies: Vec<PomDependency>,
    dependency_management: Vec<PomDependency>,
}

#[derive(Debug, Default)]
struct PomParent {
    group: Option<String>,
    artifact: Option<String>,
    version: Option<String>,
}

#[derive(Debug, Default, Clone)]
struct PomDependency {
    group: Option<String>,
    artifact: Option<String>,
    version: Option<String>,
    scope: Option<String>,
    optional: Option<String>,
    dependency_type: Option<String>,
}

fn parse_pom(text: &str) -> Result<PomModel, MavenError> {
    let root = parse_xml(text)?;
    if root.name != "project" {
        return Err(MavenError::new(
            "malformed Maven POM: root element must be project",
        ));
    }
    let mut model = PomModel {
        group: root.child_text("groupId"),
        artifact: root.child_text("artifactId"),
        version: root.child_text("version"),
        packaging: root.child_text("packaging"),
        ..PomModel::default()
    };
    if let Some(parent) = root.child("parent") {
        model.parent = Some(PomParent {
            group: parent.child_text("groupId"),
            artifact: parent.child_text("artifactId"),
            version: parent.child_text("version"),
        });
    }
    if let Some(properties) = root.child("properties") {
        for property in &properties.children {
            model
                .properties
                .insert(property.name.clone(), property.text_value());
        }
    }
    if let Some(dependencies) = root.child("dependencies") {
        model.dependencies = parse_dependency_nodes(dependencies);
    }
    if let Some(management) = root.child("dependencyManagement") {
        if let Some(dependencies) = management.child("dependencies") {
            model.dependency_management = parse_dependency_nodes(dependencies);
        }
    }
    Ok(model)
}

fn parse_dependency_nodes(container: &XmlNode) -> Vec<PomDependency> {
    container
        .children
        .iter()
        .filter(|node| node.name == "dependency")
        .map(|dependency| PomDependency {
            group: dependency.child_text("groupId"),
            artifact: dependency.child_text("artifactId"),
            version: dependency.child_text("version"),
            scope: dependency.child_text("scope"),
            optional: dependency.child_text("optional"),
            dependency_type: dependency.child_text("type"),
        })
        .collect()
}

fn resolve_dependency(
    dependency: &PomDependency,
    properties: &BTreeMap<String, String>,
    managed: &BTreeMap<(String, String), ManagedDependency>,
) -> Result<Option<ResolvedPomDependency>, MavenError> {
    let scope = dependency
        .scope
        .as_deref()
        .map(|value| resolve_required(Some(value), "dependency scope", properties))
        .transpose()?
        .unwrap_or_else(|| "compile".to_owned());
    let optional = dependency
        .optional
        .as_deref()
        .map(|value| resolve_required(Some(value), "dependency optional", properties))
        .transpose()?
        .unwrap_or_default();
    if optional.eq_ignore_ascii_case("true")
        || matches!(scope.as_str(), "test" | "provided" | "system" | "import")
    {
        return Ok(None);
    }
    let key = dependency_key(dependency, properties)?;
    let managed_dependency = managed.get(&key);
    let group = resolve_required(
        dependency.group.as_deref(),
        "dependency groupId",
        properties,
    )?;
    let artifact = resolve_required(
        dependency.artifact.as_deref(),
        "dependency artifactId",
        properties,
    )?;
    let version = match dependency.version.as_deref() {
        Some(version) => resolve_required(Some(version), "dependency version", properties)?,
        None => managed_dependency
            .map(|value| value.coordinate.version.clone())
            .ok_or_else(|| {
                MavenError::new(format!(
                    "Maven dependency {group}:{artifact} has no version and no dependencyManagement entry"
                ))
            })?,
    };
    let coordinate = Coordinate::new(group, artifact, version)?;
    let dependency_type = dependency
        .dependency_type
        .as_deref()
        .map(|value| resolve_required(Some(value), "dependency type", properties))
        .transpose()?
        .or_else(|| {
            managed_dependency.map(|value| {
                if value.is_pom {
                    "pom".to_owned()
                } else {
                    "jar".to_owned()
                }
            })
        })
        .unwrap_or_else(|| "jar".to_owned());
    Ok(Some(ResolvedPomDependency {
        coordinate,
        is_pom: dependency_type == "pom",
    }))
}

fn resolve_managed_dependency(
    dependency: &PomDependency,
    properties: &BTreeMap<String, String>,
    inherited: &BTreeMap<(String, String), ManagedDependency>,
) -> Result<ManagedDependency, MavenError> {
    let key = dependency_key(dependency, properties)?;
    let group = resolve_required(
        dependency.group.as_deref(),
        "dependencyManagement groupId",
        properties,
    )?;
    let artifact = resolve_required(
        dependency.artifact.as_deref(),
        "dependencyManagement artifactId",
        properties,
    )?;
    let version = match dependency.version.as_deref() {
        Some(version) => {
            resolve_required(Some(version), "dependencyManagement version", properties)?
        }
        None => inherited
            .get(&key)
            .map(|value| value.coordinate.version.clone())
            .ok_or_else(|| {
                MavenError::new(format!(
                    "Maven dependencyManagement entry {group}:{artifact} has no version"
                ))
            })?,
    };
    let coordinate = Coordinate::new(group, artifact, version)?;
    let scope = dependency
        .scope
        .as_deref()
        .map(|value| resolve_required(Some(value), "dependencyManagement scope", properties))
        .transpose()?
        .unwrap_or_default();
    let dependency_type = dependency
        .dependency_type
        .as_deref()
        .map(|value| resolve_required(Some(value), "dependencyManagement type", properties))
        .transpose()?
        .unwrap_or_else(|| "jar".to_owned());
    Ok(ManagedDependency {
        coordinate,
        is_pom: dependency_type == "pom" || scope == "import",
        is_import: scope == "import",
    })
}

fn dependency_key(
    dependency: &PomDependency,
    properties: &BTreeMap<String, String>,
) -> Result<(String, String), MavenError> {
    Ok((
        resolve_required(
            dependency.group.as_deref(),
            "dependency groupId",
            properties,
        )?,
        resolve_required(
            dependency.artifact.as_deref(),
            "dependency artifactId",
            properties,
        )?,
    ))
}

fn resolve_required(
    value: Option<&str>,
    field: &str,
    properties: &BTreeMap<String, String>,
) -> Result<String, MavenError> {
    let value = value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| MavenError::new(format!("Maven {field} is missing")))?;
    interpolate(value, properties).map_err(|error| MavenError::new(format!("{field}: {error}")))
}

fn resolve_known_properties(properties: &mut BTreeMap<String, String>) {
    for _ in 0..=properties.len() {
        let before = properties.clone();
        let mut changed = false;
        for (key, value) in &before {
            let resolved = replace_known(value, &before);
            if resolved != *value {
                properties.insert(key.clone(), resolved);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

fn replace_known(value: &str, properties: &BTreeMap<String, String>) -> String {
    let mut result = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find("${") {
        result.push_str(&rest[..start]);
        let suffix = &rest[start + 2..];
        let Some(end) = suffix.find('}') else {
            result.push_str(&rest[start..]);
            break;
        };
        let key = &suffix[..end];
        let token = &suffix[..end + 1];
        if let Some(replacement) = properties.get(key) {
            result.push_str(replacement);
        } else {
            result.push_str("${");
            result.push_str(token);
        }
        rest = &suffix[end + 1..];
    }
    result.push_str(rest);
    result
}

fn interpolate(value: &str, properties: &BTreeMap<String, String>) -> Result<String, String> {
    let mut result = value.to_owned();
    for _ in 0..=properties.len() {
        let replaced = replace_known(&result, properties);
        if replaced == result {
            break;
        }
        result = replaced;
    }
    if let Some(start) = result.find("${") {
        return Err(format!(
            "unresolved Maven property in {:?}",
            &result[start..]
        ));
    }
    Ok(result)
}

fn is_dynamic_version(version: &str) -> bool {
    version.contains('*')
        || version.contains('+')
        || version.contains('[')
        || version.contains(']')
        || version.contains('(')
        || version.contains(')')
}

#[derive(Debug, Clone)]
struct XmlNode {
    name: String,
    text: String,
    children: Vec<XmlNode>,
}

impl XmlNode {
    fn child(&self, name: &str) -> Option<&XmlNode> {
        self.children.iter().find(|child| child.name == name)
    }

    fn child_text(&self, name: &str) -> Option<String> {
        self.child(name).map(XmlNode::text_value)
    }

    fn text_value(&self) -> String {
        xml_unescape(self.text.trim())
    }
}

fn parse_xml(text: &str) -> Result<XmlNode, MavenError> {
    let bytes = text.as_bytes();
    let mut roots = Vec::new();
    let mut stack: Vec<XmlNode> = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'<' {
            let end = text[index..]
                .find('<')
                .map(|offset| index + offset)
                .unwrap_or(bytes.len());
            if let Some(node) = stack.last_mut() {
                node.text.push_str(&text[index..end]);
            }
            index = end;
            continue;
        }
        if text[index..].starts_with("<!--") {
            let end = text[index + 4..]
                .find("-->")
                .map(|offset| index + 4 + offset + 3)
                .ok_or_else(|| MavenError::new("malformed Maven POM: unterminated comment"))?;
            index = end;
            continue;
        }
        if text[index..].starts_with("<![CDATA[") {
            let content_start = index + 9;
            let end = text[content_start..]
                .find("]]>")
                .map(|offset| content_start + offset)
                .ok_or_else(|| MavenError::new("malformed Maven POM: unterminated CDATA"))?;
            if let Some(node) = stack.last_mut() {
                node.text.push_str(&text[content_start..end]);
            }
            index = end + 3;
            continue;
        }
        let end = xml_tag_end(text, index + 1)
            .ok_or_else(|| MavenError::new("malformed Maven POM: unterminated tag"))?;
        let raw = text[index + 1..end].trim();
        if raw.starts_with('?') || raw.starts_with('!') {
            index = end + 1;
            continue;
        }
        if let Some(name) = raw.strip_prefix('/') {
            let name = xml_local_name(name.trim());
            let node = stack
                .pop()
                .ok_or_else(|| MavenError::new("malformed Maven POM: unexpected closing tag"))?;
            if node.name != name {
                return Err(MavenError::new(format!(
                    "malformed Maven POM: closing tag {name} does not match {}",
                    node.name
                )));
            }
            if let Some(parent) = stack.last_mut() {
                parent.children.push(node);
            } else {
                roots.push(node);
            }
        } else {
            let self_closing = raw.ends_with('/');
            let contents = raw.trim_end_matches('/').trim();
            let (name, _attributes) = parse_xml_start(contents)?;
            let node = XmlNode {
                name,
                text: String::new(),
                children: Vec::new(),
            };
            if self_closing {
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(node);
                } else {
                    roots.push(node);
                }
            } else {
                stack.push(node);
            }
        }
        index = end + 1;
    }
    if !stack.is_empty() {
        return Err(MavenError::new("malformed Maven POM: unclosed tag"));
    }
    if roots.len() != 1 {
        return Err(MavenError::new(
            "malformed Maven POM: expected one root element",
        ));
    }
    Ok(roots.remove(0))
}

fn xml_tag_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote = None;
    for index in start..bytes.len() {
        let value = bytes[index];
        if let Some(expected) = quote {
            if value == expected {
                quote = None;
            }
        } else if value == b'\'' || value == b'"' {
            quote = Some(value);
        } else if value == b'>' {
            return Some(index);
        }
    }
    None
}

fn parse_xml_start(text: &str) -> Result<(String, BTreeMap<String, String>), MavenError> {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() && !bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    if index == 0 {
        return Err(MavenError::new("malformed Maven POM: empty tag"));
    }
    let name = xml_local_name(&text[..index]);
    let mut attributes = BTreeMap::new();
    while index < bytes.len() {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let key_start = index;
        while index < bytes.len() && !bytes[index].is_ascii_whitespace() && bytes[index] != b'=' {
            index += 1;
        }
        let key = xml_local_name(&text[key_start..index]);
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if bytes.get(index) != Some(&b'=') {
            return Err(MavenError::new(
                "malformed Maven POM: attribute has no value",
            ));
        }
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let quote = *bytes
            .get(index)
            .ok_or_else(|| MavenError::new("malformed Maven POM: attribute has no value"))?;
        if quote != b'\'' && quote != b'"' {
            return Err(MavenError::new(
                "malformed Maven POM: attribute value must be quoted",
            ));
        }
        index += 1;
        let value_start = index;
        while index < bytes.len() && bytes[index] != quote {
            index += 1;
        }
        if index >= bytes.len() {
            return Err(MavenError::new(
                "malformed Maven POM: unterminated attribute",
            ));
        }
        attributes.insert(key, xml_unescape(&text[value_start..index]));
        index += 1;
    }
    Ok((name, attributes))
}

fn xml_local_name(value: &str) -> String {
    value
        .trim()
        .rsplit(':')
        .next()
        .unwrap_or_default()
        .to_owned()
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

    fn temp_repo() -> (PathBuf, PathBuf) {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = env::temp_dir().join(format!("gradle-rs-maven-{id}"));
        let repo = root.join("repository");
        fs::create_dir_all(&repo).unwrap();
        (root, repo)
    }

    fn write_pom(repo: &Path, coordinate: &str, pom: &str, jar: bool) {
        let coordinate = parse_coordinate(coordinate).unwrap();
        let directory = repo.join(coordinate.relative_path());
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join(coordinate.pom_name()), pom).unwrap();
        if jar {
            fs::write(directory.join(coordinate.jar_name()), b"jar").unwrap();
        }
    }

    #[test]
    fn parses_maven_coordinates() {
        assert_eq!(
            parse_coordinate("org.example:widget:1.2").unwrap().group,
            "org.example"
        );
        assert!(parse_coordinate("org.example:widget").is_err());
        assert!(parse_coordinate("org.example:widget:1.+").is_err());
    }

    #[test]
    fn strips_comments_without_touching_urls() {
        let script = "implementation 'org.example:one:1' // ignored\n/* implementation 'bad:x:1' */\nurl = uri('https://repo.example/中文')\n// 中文注释";
        assert_eq!(parse_dependencies(script).unwrap().len(), 1);
        let stripped = strip_comments(script);
        assert_eq!(stripped.matches("https://").count(), 1);
        assert!(stripped.contains("中文"));
        assert!(!stripped.contains("中文注释"));
    }

    #[test]
    fn skips_non_compile_dependencies_before_version_resolution() {
        let (root, repo) = temp_repo();
        write_pom(
            &repo,
            "fixture:root:1",
            "<project><groupId>fixture</groupId><artifactId>root</artifactId><version>1</version><dependencies><dependency><groupId>fixture</groupId><artifactId>test-only</artifactId><scope>test</scope></dependency><dependency><groupId>fixture</groupId><artifactId>optional-only</artifactId><optional>true</optional></dependency><dependency><groupId>fixture</groupId><artifactId>compile</artifactId><version>2</version></dependency></dependencies></project>",
            true,
        );
        write_pom(
            &repo,
            "fixture:compile:2",
            "<project><groupId>fixture</groupId><artifactId>compile</artifactId><version>2</version></project>",
            true,
        );
        let resolved = MavenResolver::new(vec![repo])
            .resolve(&[parse_coordinate("fixture:root:1").unwrap()])
            .unwrap();
        assert!(resolved
            .iter()
            .any(|item| item.coordinate.to_string() == "fixture:compile:2"));
        assert!(!resolved
            .iter()
            .any(|item| item.coordinate.to_string() == "fixture:test-only:1"));
        assert!(!resolved
            .iter()
            .any(|item| item.coordinate.to_string() == "fixture:optional-only:1"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn resolves_properties_parent_management_and_bom() {
        let (root, repo) = temp_repo();
        write_pom(
            &repo,
            "fixture:parent:1",
            "<project><groupId>fixture</groupId><artifactId>parent</artifactId><version>1</version><properties><dep.version>2</dep.version></properties><dependencyManagement><dependencies><dependency><groupId>fixture</groupId><artifactId>child</artifactId><version>${dep.version}</version></dependency></dependencies></dependencyManagement></project>",
            false,
        );
        write_pom(
            &repo,
            "fixture:bom:1",
            "<project><groupId>fixture</groupId><artifactId>bom</artifactId><version>1</version><packaging>pom</packaging><dependencyManagement><dependencies><dependency><groupId>fixture</groupId><artifactId>bom-child</artifactId><version>3</version></dependency></dependencies></dependencyManagement></project>",
            false,
        );
        write_pom(
            &repo,
            "fixture:child:2",
            "<project><parent><groupId>fixture</groupId><artifactId>parent</artifactId><version>1</version></parent><artifactId>child</artifactId><version>2</version><dependencies><dependency><groupId>fixture</groupId><artifactId>leaf</artifactId><version>9</version></dependency><dependency><groupId>fixture</groupId><artifactId>bom-child</artifactId><type>pom</type></dependency></dependencies><dependencyManagement><dependencies><dependency><groupId>fixture</groupId><artifactId>bom</artifactId><version>1</version><type>pom</type><scope>import</scope></dependency></dependencies></dependencyManagement></project>",
            true,
        );
        write_pom(
            &repo,
            "fixture:leaf:9",
            "<project><groupId>fixture</groupId><artifactId>leaf</artifactId><version>9</version></project>",
            true,
        );
        write_pom(
            &repo,
            "fixture:bom-child:3",
            "<project><groupId>fixture</groupId><artifactId>bom-child</artifactId><version>3</version><packaging>pom</packaging></project>",
            false,
        );
        let resolved = MavenResolver::new(vec![repo])
            .resolve(&[parse_coordinate("fixture:child:2").unwrap()])
            .unwrap();
        assert!(resolved
            .iter()
            .any(|item| item.coordinate.to_string() == "fixture:leaf:9"));
        assert!(resolved
            .iter()
            .any(|item| item.coordinate.to_string() == "fixture:bom:1" && item.jar_path.is_none()));
        assert!(resolved
            .iter()
            .any(|item| item.coordinate.to_string() == "fixture:bom-child:3"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn detects_dependency_cycles_before_recursing() {
        let (root, repo) = temp_repo();
        write_pom(
            &repo,
            "fixture:a:1",
            "<project><groupId>fixture</groupId><artifactId>a</artifactId><version>1</version><dependencies><dependency><groupId>fixture</groupId><artifactId>b</artifactId><version>1</version></dependency></dependencies></project>",
            true,
        );
        write_pom(
            &repo,
            "fixture:b:1",
            "<project><groupId>fixture</groupId><artifactId>b</artifactId><version>1</version><dependencies><dependency><groupId>fixture</groupId><artifactId>a</artifactId><version>1</version></dependency></dependencies></project>",
            true,
        );
        let error = MavenResolver::new(vec![repo])
            .resolve(&[parse_coordinate("fixture:a:1").unwrap()])
            .unwrap_err();
        assert!(error.message.contains("dependency cycle"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_pom_has_specific_diagnostic() {
        let (root, repo) = temp_repo();
        let error = MavenResolver::new(vec![repo])
            .resolve(&[parse_coordinate("org.example:missing:1").unwrap()])
            .unwrap_err();
        assert!(error.message.contains("offline Maven POM"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_jar_is_rejected_for_regular_artifacts() {
        let (root, repo) = temp_repo();
        write_pom(
            &repo,
            "fixture:missing-jar:1",
            "<project><groupId>fixture</groupId><artifactId>missing-jar</artifactId><version>1</version></project>",
            false,
        );
        let error = MavenResolver::new(vec![repo])
            .resolve(&[parse_coordinate("fixture:missing-jar:1").unwrap()])
            .unwrap_err();
        assert!(error.message.contains("missing JAR"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_dependency_version_is_not_silently_resolved() {
        let (root, repo) = temp_repo();
        write_pom(
            &repo,
            "fixture:bad:1",
            "<project><groupId>fixture</groupId><artifactId>bad</artifactId><version>1</version><dependencies><dependency><groupId>fixture</groupId><artifactId>leaf</artifactId></dependency></dependencies></project>",
            true,
        );
        let error = MavenResolver::new(vec![repo])
            .resolve(&[parse_coordinate("fixture:bad:1").unwrap()])
            .unwrap_err();
        assert!(error
            .message
            .contains("no version and no dependencyManagement"));
        fs::remove_dir_all(root).unwrap();
    }
}
