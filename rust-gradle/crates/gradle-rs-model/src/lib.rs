use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildModel {
    pub root_dir: PathBuf,
    pub root_project: String,
    pub projects: BTreeMap<String, ProjectModel>,
}

impl BuildModel {
    pub fn project(&self, path: &str) -> Option<&ProjectModel> {
        self.projects.get(path)
    }

    pub fn project_mut(&mut self, path: &str) -> Option<&mut ProjectModel> {
        self.projects.get_mut(path)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectModel {
    pub path: String,
    pub name: String,
    pub dir: PathBuf,
    pub java_plugin: bool,
    pub source_compatibility: Option<String>,
    pub target_compatibility: Option<String>,
    pub dependencies: Vec<ResolvedDependency>,
    pub project_dependencies: Vec<String>,
    pub tasks: BTreeMap<String, TaskModel>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDependency {
    pub coordinate: String,
    pub jar_path: PathBuf,
    pub jar_size: u64,
    pub jar_modified: Option<SystemTime>,
}

impl ProjectModel {
    pub fn new(path: String, name: String, dir: PathBuf) -> Self {
        Self {
            path,
            name,
            dir,
            java_plugin: false,
            source_compatibility: None,
            target_compatibility: None,
            dependencies: Vec::new(),
            project_dependencies: Vec::new(),
            tasks: BTreeMap::new(),
        }
    }

    pub fn add_task(&mut self, task: TaskModel) {
        self.tasks.insert(task.name.clone(), task);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskModel {
    pub name: String,
    pub dependencies: Vec<String>,
    pub action: TaskAction,
}

impl TaskModel {
    pub fn new(name: impl Into<String>, action: TaskAction) -> Self {
        Self {
            name: name.into(),
            dependencies: Vec::new(),
            action,
        }
    }

    pub fn depends_on(mut self, dependencies: &[&str]) -> Self {
        self.dependencies = dependencies
            .iter()
            .map(|value| (*value).to_owned())
            .collect();
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskAction {
    Noop,
    Clean,
    CompileJava,
    ProcessResources,
    Jar,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSnapshot {
    pub path: PathBuf,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSnapshot {
    pub task_path: String,
    pub inputs: Vec<FileSnapshot>,
    pub outputs: Vec<FileSnapshot>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_dependencies_are_owned_by_the_task() {
        let task = TaskModel::new("jar", TaskAction::Jar).depends_on(&["classes"]);
        assert_eq!(task.dependencies, vec!["classes"]);
    }

    #[test]
    fn project_paths_are_stored_in_a_sorted_map() {
        let mut build = BuildModel {
            root_dir: PathBuf::from("."),
            root_project: ":".to_owned(),
            projects: BTreeMap::new(),
        };
        build.projects.insert(
            ":z".to_owned(),
            ProjectModel::new(":z".to_owned(), "z".to_owned(), PathBuf::from("z")),
        );
        build.projects.insert(
            ":a".to_owned(),
            ProjectModel::new(":a".to_owned(), "a".to_owned(), PathBuf::from("a")),
        );
        assert_eq!(
            build.projects.keys().cloned().collect::<Vec<_>>(),
            vec![":a", ":z"]
        );
    }
}
