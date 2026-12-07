use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde::Deserialize;

use super::{canonical_file, invalid, BuildContext, Options};

pub(super) struct Compilation {
    pub context: BuildContext,
    pub scratch: PathBuf,
    pub compiler: PathBuf,
    pub sdk: PathBuf,
    pub arguments: Vec<String>,
    pub inputs: Vec<PathBuf>,
    pub sources: BTreeSet<PathBuf>,
    pub analyzers: Vec<PathBuf>,
}

struct Project {
    file: PathBuf,
    configuration: Option<String>,
    platform: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Properties {
    #[serde(rename = "MSBuildBinPath")]
    ms_build_bin_path: PathBuf,
    roslyn_targets_path: PathBuf,
    target_framework: String,
    target_frameworks: String,
    configuration: String,
    platform: String,
    language: String,
    csc_tool_path: String,
    csc_tool_exe: String,
    custom_after_microsoft_common_targets: PathBuf,
}

const PROPERTIES: &str = concat!(
    "-getProperty:MSBuildBinPath,RoslynTargetsPath,TargetFramework,TargetFrameworks,",
    "Configuration,Platform,Language,CscToolPath,CscToolExe,CustomAfterMicrosoftCommonTargets",
);

pub(super) fn collect(
    selection: &Path,
    solution: bool,
    options: &Options,
    work: &Path,
) -> io::Result<Vec<Compilation>> {
    let capture = work.join("capture.targets");
    fs::write(&capture, include_str!("capture.targets"))?;
    let projects = if solution {
        solution_projects(selection, options, work)?
    } else {
        vec![Project {
            file: selection.to_path_buf(),
            configuration: options.configuration.clone(),
            platform: options.platform.clone(),
        }]
    };
    let mut compilations = Vec::new();
    for project in projects {
        let mut query = project.command();
        if solution {
            solution_properties(&mut query, selection, work);
        }
        let outer = read_properties(query.arg(PROPERTIES), &project.file)?;
        let declared = if outer.target_frameworks.is_empty() {
            vec![outer.target_framework.as_str()]
        } else {
            outer
                .target_frameworks
                .split(';')
                .filter(|item| !item.is_empty())
                .collect()
        };
        if declared.is_empty() || declared.contains(&"") {
            return Err(invalid(format!(
                "{} declares no target framework",
                project.file.display()
            )));
        }
        let frameworks = match options.framework.as_deref() {
            Some(requested) => vec![*declared
                .iter()
                .find(|framework| framework.eq_ignore_ascii_case(requested))
                .ok_or_else(|| {
                    invalid(format!(
                        "{} does not target {requested}",
                        project.file.display()
                    ))
                })?],
            None => declared,
        };
        for framework in frameworks {
            let scratch = work.join(format!("context-{}", compilations.len()));
            fs::create_dir(&scratch)?;
            let mut command = project.command();
            if solution {
                solution_properties(&mut command, selection, work);
            }
            command.arg("-target:Compile").arg(PROPERTIES);
            property(&mut command, "TargetFramework", framework);
            path_property(&mut command, "CustomAfterMicrosoftCommonTargets", &capture);
            if !outer
                .custom_after_microsoft_common_targets
                .as_os_str()
                .is_empty()
            {
                path_property(
                    &mut command,
                    "RugScanOriginalTargets",
                    &outer.custom_after_microsoft_common_targets,
                );
            }
            path_property(&mut command, "RugScanProject", &project.file);
            path_property(&mut command, "RugScanCapture", &scratch);
            let evaluated = read_properties(&mut command, &project.file)?;
            if evaluated.language != "C#" {
                return Err(invalid(format!(
                    "{} is not an MSBuild C# project",
                    project.file.display()
                )));
            }
            if evaluated.target_framework != framework {
                return Err(io::Error::other(format!(
                    "MSBuild did not select target framework {framework} for {}",
                    project.file.display()
                )));
            }
            let compiler_directory = evaluated.roslyn_targets_path.join("bincore");
            let standard_tool_path = evaluated.csc_tool_path.is_empty()
                || Path::new(&evaluated.csc_tool_path) == compiler_directory;
            let standard_tool_name = matches!(
                evaluated.csc_tool_exe.as_str(),
                "" | "csc" | "csc.exe" | "csc.dll"
            );
            if !standard_tool_path || !standard_tool_name {
                return Err(invalid(format!(
                    "{} overrides the SDK C# compiler",
                    project.file.display()
                )));
            }
            let compiler = canonical_file(&compiler_directory.join("csc.dll"))?;
            let arguments = lines(&scratch.join("arguments"))?;
            if arguments.is_empty() {
                return Err(io::Error::other(format!(
                    "no C# compiler arguments for {} ({framework})",
                    project.file.display()
                )));
            }
            let inputs = lines(&scratch.join("inputs"))?
                .into_iter()
                .map(PathBuf::from)
                .collect();
            let directory = project.file.parent().expect("absolute project path");
            let sources = lines(&scratch.join("sources"))?
                .into_iter()
                .map(|path| crate::absolute_path(Path::new(&path), directory))
                .collect();
            let analyzers = lines(&scratch.join("analyzers"))?
                .into_iter()
                .map(PathBuf::from)
                .collect();
            compilations.push(Compilation {
                context: BuildContext {
                    project: project.file.clone(),
                    configuration: evaluated.configuration,
                    platform: evaluated.platform,
                    framework: evaluated.target_framework,
                },
                scratch,
                compiler,
                sdk: evaluated.ms_build_bin_path,
                arguments,
                inputs,
                sources,
                analyzers,
            });
        }
    }
    Ok(compilations)
}

fn solution_projects(selection: &Path, options: &Options, work: &Path) -> io::Result<Vec<Project>> {
    let probe = work.join("solution.targets");
    fs::write(&probe, include_str!("solution.targets"))?;
    let mut command = msbuild(selection);
    set_build(
        &mut command,
        options.configuration.as_deref(),
        options.platform.as_deref(),
    );
    command.arg("-target:ValidateSolutionConfiguration");
    path_property(&mut command, "DirectorySolutionTargetsPath", &probe);
    path_property(&mut command, "RugScanSelection", work);
    checked(
        command.output().map_err(dotnet_error)?,
        "MSBuild solution selection",
        selection,
    )?;
    let files = lines(&work.join("projects"))?;
    let contexts = lines(&work.join("contexts"))?;
    if files.len() != contexts.len() {
        return Err(io::Error::other(
            "MSBuild reported mismatched project and build contexts",
        ));
    }
    let mut projects = Vec::new();
    for (path, context) in files.iter().map(Path::new).zip(contexts) {
        if !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("csproj"))
        {
            continue;
        }
        let (configuration, platform) = context.trim().split_once('|').ok_or_else(|| {
            io::Error::other(format!("invalid MSBuild solution context: {context:?}"))
        })?;
        projects.push(Project {
            file: canonical_file(path)?,
            configuration: Some(configuration.to_owned()),
            platform: Some(platform.to_owned()),
        });
    }
    if projects.is_empty() {
        return Err(invalid(
            "the selected solution configuration has no C# projects enabled for build",
        ));
    }
    projects.sort_by(|first, second| first.file.cmp(&second.file));
    projects.dedup_by(|first, second| {
        first.file == second.file
            && first.configuration == second.configuration
            && first.platform == second.platform
    });
    Ok(projects)
}

fn solution_properties(command: &mut Command, selection: &Path, work: &Path) {
    path_property(
        command,
        "RugScanSolutionContext",
        &work.join("solution-context.xml"),
    );
    property(command, "BuildingSolutionFile", "true");
    let directory = selection
        .parent()
        .expect("absolute solution path has a parent");
    let mut solution_dir = directory.as_os_str().to_os_string();
    solution_dir.push(std::path::MAIN_SEPARATOR_STR);
    property(command, "SolutionDir", &solution_dir.to_string_lossy());
    path_property(command, "SolutionPath", selection);
    property(
        command,
        "SolutionName",
        &selection.file_stem().unwrap_or_default().to_string_lossy(),
    );
    property(
        command,
        "SolutionFileName",
        &selection.file_name().unwrap_or_default().to_string_lossy(),
    );
    let extension = selection.extension().unwrap_or_default().to_string_lossy();
    property(command, "SolutionExt", &format!(".{extension}"));
}

impl Project {
    fn command(&self) -> Command {
        let mut command = msbuild(&self.file);
        set_build(
            &mut command,
            self.configuration.as_deref(),
            self.platform.as_deref(),
        );
        command
    }
}

fn set_build(command: &mut Command, configuration: Option<&str>, platform: Option<&str>) {
    if let Some(configuration) = configuration {
        property(command, "Configuration", configuration);
    }
    if let Some(platform) = platform {
        property(command, "Platform", platform);
    }
}

fn msbuild(selection: &Path) -> Command {
    let mut command = dotnet();
    command.arg("msbuild").arg(selection).args([
        "-nologo",
        "-verbosity:quiet",
        "-nodeReuse:false",
        "-maxCpuCount:1",
        "-property:UseSharedCompilation=false",
    ]);
    command.current_dir(
        selection
            .parent()
            .expect("absolute selection path has a parent"),
    );
    command
}

pub(super) fn dotnet() -> Command {
    let mut command = Command::new("dotnet");
    command
        .env("DOTNET_CLI_UI_LANGUAGE", "en-US")
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1");
    command
}

pub(super) fn dotnet_error(error: io::Error) -> io::Error {
    if error.kind() == io::ErrorKind::NotFound {
        io::Error::new(
            error.kind(),
            "project scans require dotnet and a supported SDK on PATH",
        )
    } else {
        error
    }
}

fn property(command: &mut Command, name: &str, value: &str) {
    let escaped = value
        .replace('%', "%25")
        .replace(';', "%3B")
        .replace(',', "%2C")
        .replace('"', "%22");
    command.arg(format!("-property:{name}={escaped}"));
}

fn path_property(command: &mut Command, name: &str, path: &Path) {
    property(command, name, &path.to_string_lossy());
}

fn read_properties(command: &mut Command, project: &Path) -> io::Result<Properties> {
    #[derive(Deserialize)]
    struct Query {
        #[serde(rename = "Properties")]
        properties: Properties,
    }
    let output = checked(command.output().map_err(dotnet_error)?, "MSBuild", project)?;
    let body = String::from_utf8_lossy(&output.stdout);
    let json = body
        .lines()
        .skip_while(|line| line.trim() != "{")
        .collect::<Vec<_>>()
        .join("\n");
    let Query { properties } = serde_json::from_str(&json).map_err(|error| {
        io::Error::other(format!(
            "MSBuild did not return project properties for {}: {error}",
            project.display()
        ))
    })?;
    Ok(properties)
}

pub(super) fn checked(output: Output, tool: &str, file: &Path) -> io::Result<Output> {
    if output.status.success() {
        return Ok(output);
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let details = stderr
        .lines()
        .chain(stdout.lines())
        .take(30)
        .collect::<Vec<_>>()
        .join("\n");
    Err(io::Error::other(format!(
        "{tool} failed for {} ({}): {details}",
        file.display(),
        output.status
    )))
}

fn lines(path: &Path) -> io::Result<Vec<String>> {
    let value = fs::read_to_string(path).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("MSBuild did not produce {}: {error}", path.display()),
        )
    })?;
    Ok(value
        .trim_start_matches('\u{feff}')
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}
